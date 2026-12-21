use super::{validate_downloaded_installer, validate_installer_matches_target};
use crate::core::download_scheduler::DownloadOutcome;
use crate::error::{AppError, AppResult};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

// SHA-1 is required for Mojang content addressing. Process fixed-size blocks to
// avoid loading entire client archives into memory.
pub(super) fn file_sha1(path: &Path) -> AppResult<String> {
    let mut reader = std::io::BufReader::new(File::open(path)?);
    let mut h = [
        0x67452301u32,
        0xefcdab89,
        0x98badcfe,
        0x10325476,
        0xc3d2e1f0,
    ];
    let mut count = 0u64;
    let mut padded = false;
    loop {
        let mut block = [0u8; 64];
        let mut used = 0;
        if !padded {
            while used < 64 {
                let n = reader.read(&mut block[used..])?;
                if n == 0 {
                    block[used] = 0x80;
                    padded = true;
                    break;
                }
                used += n;
                count += n as u64;
            }
        }
        let last = padded && used < 56;
        if last {
            block[56..].copy_from_slice(&count.wrapping_mul(8).to_be_bytes());
        }
        let mut w = [0u32; 80];
        for (word, bytes) in w.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, word) in w.into_iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5a827999),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (state, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *state = state.wrapping_add(v);
        }
        if last {
            break;
        }
    }
    Ok(h.iter().map(|v| format!("{v:08x}")).collect())
}

pub(crate) fn valid_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn file_sha256(path: &Path) -> AppResult<String> {
    let mut reader = std::io::BufReader::new(File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub(crate) fn verified(path: &Path, meta: &Value) -> AppResult<bool> {
    verify_file(path, meta, None)
}

// Scheduled downloads already hash every byte, including any resumed prefix.
// Reuse those digests to avoid rereading every asset and the entire client JAR.
pub(super) fn verify_file(
    path: &Path,
    meta: &Value,
    outcome: Option<&DownloadOutcome>,
) -> AppResult<bool> {
    let size = meta
        .get("size")
        .map(|v| {
            v.as_u64()
                .ok_or_else(|| AppError::InvalidInput("下载大小无效".into()))
        })
        .transpose()?;
    let sha = meta
        .get("sha1")
        .or_else(|| meta.get("hash"))
        .map(|v| {
            v.as_str()
                .filter(|s| valid_hash(s))
                .ok_or_else(|| AppError::InvalidInput("SHA-1 无效".into()))
        })
        .transpose()?;
    let sha256 = meta
        .get("sha256")
        .map(|v| {
            v.as_str()
                .filter(|s| valid_sha256(s))
                .ok_or_else(|| AppError::InvalidInput("SHA-256 无效".into()))
        })
        .transpose()?;
    if !path.is_file() {
        return Ok(false);
    }
    let len = fs::metadata(path)?.len();
    if outcome.is_some_and(|o| o.bytes_written != len)
        || size.is_some_and(|s| s != len)
        || (len == 0 && size != Some(0))
    {
        return Ok(false);
    }
    if let Some(hash) = sha256 {
        let actual = match outcome {
            Some(o) => o.sha256.as_str(),
            None => &file_sha256(path)?,
        };
        if !actual.eq_ignore_ascii_case(hash) {
            return Ok(false);
        }
    }
    if let Some(hash) = sha {
        let actual = match outcome {
            Some(o) => o.sha1.as_str(),
            None => &file_sha1(path)?,
        };
        if !actual.eq_ignore_ascii_case(hash) {
            return Ok(false);
        }
    }
    if meta["installer"] == true {
        let Ok((ip, profile)) = validate_downloaded_installer(path) else {
            return Ok(false);
        };
        if let (Some(kind), Some(mc)) = (
            meta.get("expectedLoaderKind").and_then(Value::as_str),
            meta.get("expectedMcVersion").and_then(Value::as_str),
        ) {
            let expected_ver = meta.get("expectedLoaderVersion").and_then(Value::as_str);
            if validate_installer_matches_target(&ip, &profile, kind, mc, expected_ver).is_err() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Cache hit check for already-downloaded libraries/assets during repeat launches.
/// When `strict_hash` is `true`, delegates to full SHA-1 / size / installer integrity verification via `verified`.
/// Otherwise performs a fast existence and exact byte-length check via `stat`.
pub(crate) fn verified_cached_with_options(
    path: &Path,
    meta: &Value,
    strict_hash: bool,
) -> AppResult<bool> {
    if strict_hash {
        return verified(path, meta);
    }
    let size = meta
        .get("size")
        .map(|v| {
            v.as_u64()
                .ok_or_else(|| AppError::InvalidInput("下载大小无效".into()))
        })
        .transpose()?;
    if !path.is_file() {
        return Ok(false);
    }
    let len = fs::metadata(path)?.len();
    if size.is_some_and(|s| s != len) || (len == 0 && size != Some(0)) {
        return Ok(false);
    }
    Ok(true)
}

/// Fast cache hit check for already-downloaded libraries/assets during repeat launches.
/// Automatically upgrades to full strict verification when `meta["strictHash"] == true` or `meta["installer"] == true`.
pub(crate) fn verified_cached(path: &Path, meta: &Value) -> AppResult<bool> {
    let strict = meta["strictHash"] == true || meta["installer"] == true;
    verified_cached_with_options(path, meta, strict)
}
