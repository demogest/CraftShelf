use crate::core::marketplace::LegacyDigest;
use crate::error::AppResult;
use sha2::{Digest, Sha256, Sha512};
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Multi-algorithm hashes computed in a single streaming pass over a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHashes {
    pub sha256: String,
    pub sha512: String,
    pub sha1: String,
    pub md5: String,
    pub curseforge_murmur2: u32,
    pub size: u64,
}

#[inline]
fn is_cf_whitespace(b: u8) -> bool {
    matches!(b, 0x09 | 0x0A | 0x0D | 0x20)
}

/// Compute CurseForge's normalized MurmurHash2 (32-bit, seed = 1, whitespace stripped).
pub fn curseforge_murmur2_bytes(data: &[u8]) -> u32 {
    let mut normalized_len: u32 = 0;
    for &b in data {
        if !is_cf_whitespace(b) {
            normalized_len = normalized_len.wrapping_add(1);
        }
    }
    curseforge_murmur2_with_len(
        data.iter().copied().filter(|&b| !is_cf_whitespace(b)),
        normalized_len,
    )
}

fn curseforge_murmur2_with_len<I: Iterator<Item = u8>>(iter: I, normalized_len: u32) -> u32 {
    const M: u32 = 0x5bd1_e995;
    const R: u32 = 24;
    const SEED: u32 = 1;

    let mut h: u32 = SEED ^ normalized_len;
    let mut buf = [0u8; 4];
    let mut count = 0usize;

    for b in iter {
        buf[count] = b;
        count += 1;
        if count == 4 {
            let mut k = u32::from_le_bytes(buf);
            k = k.wrapping_mul(M);
            k ^= k >> R;
            k = k.wrapping_mul(M);
            h = h.wrapping_mul(M);
            h ^= k;
            count = 0;
        }
    }

    match count {
        3 => {
            h ^= (buf[2] as u32) << 16;
            h ^= (buf[1] as u32) << 8;
            h ^= buf[0] as u32;
            h = h.wrapping_mul(M);
        }
        2 => {
            h ^= (buf[1] as u32) << 8;
            h ^= buf[0] as u32;
            h = h.wrapping_mul(M);
        }
        1 => {
            h ^= buf[0] as u32;
            h = h.wrapping_mul(M);
        }
        _ => {}
    }

    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

/// Compute CurseForge normalized MurmurHash2 for a file on disk using two lightweight passes
/// (pass 1 counts normalized length without buffering whole file in memory).
pub fn curseforge_murmur2_file(path: &Path) -> AppResult<u32> {
    let mut buf = [0u8; 65536];
    let mut normalized_len: u32 = 0;
    {
        let mut f = File::open(path)?;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            for &b in &buf[..n] {
                if !is_cf_whitespace(b) {
                    normalized_len = normalized_len.wrapping_add(1);
                }
            }
        }
    }

    const M: u32 = 0x5bd1_e995;
    const R: u32 = 24;
    const SEED: u32 = 1;
    let mut h: u32 = SEED ^ normalized_len;
    let mut rem = [0u8; 4];
    let mut count = 0usize;

    let mut f = File::open(path)?;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            if is_cf_whitespace(b) {
                continue;
            }
            rem[count] = b;
            count += 1;
            if count == 4 {
                let mut k = u32::from_le_bytes(rem);
                k = k.wrapping_mul(M);
                k ^= k >> R;
                k = k.wrapping_mul(M);
                h = h.wrapping_mul(M);
                h ^= k;
                count = 0;
            }
        }
    }
    match count {
        3 => {
            h ^= (rem[2] as u32) << 16;
            h ^= (rem[1] as u32) << 8;
            h ^= rem[0] as u32;
            h = h.wrapping_mul(M);
        }
        2 => {
            h ^= (rem[1] as u32) << 8;
            h ^= rem[0] as u32;
            h = h.wrapping_mul(M);
        }
        1 => {
            h ^= rem[0] as u32;
            h = h.wrapping_mul(M);
        }
        _ => {}
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    Ok(h)
}

/// Compute SHA-256, SHA-512, SHA-1, MD5, CurseForge MurmurHash2, and file size.
pub fn compute_file_hashes(path: &Path) -> AppResult<FileHashes> {
    let mut f = File::open(path)?;
    let mut sha256 = Sha256::new();
    let mut sha512 = Sha512::new();
    let mut sha1 = LegacyDigest::new(true);
    let mut md5 = LegacyDigest::new(false);
    let mut buf = [0u8; 65536];
    let mut size: u64 = 0;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let slice = &buf[..n];
        size = size.saturating_add(n as u64);
        sha256.update(slice);
        sha512.update(slice);
        sha1.update(slice);
        md5.update(slice);
    }
    drop(f);
    let murmur2 = curseforge_murmur2_file(path)?;
    Ok(FileHashes {
        sha256: hex::encode(sha256.finalize()),
        sha512: hex::encode(sha512.finalize()),
        sha1: sha1.finish(),
        md5: md5.finish(),
        curseforge_murmur2: murmur2,
        size,
    })
}

/// Compute SHA-1 and SHA-512 together in a single streaming pass (used during `.mrpack` export).
pub fn compute_sha1_and_sha512(path: &Path) -> AppResult<(String, String, u64)> {
    let mut f = File::open(path)?;
    let mut sha512 = Sha512::new();
    let mut sha1 = LegacyDigest::new(true);
    let mut buf = [0u8; 65536];
    let mut size: u64 = 0;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let slice = &buf[..n];
        size = size.saturating_add(n as u64);
        sha512.update(slice);
        sha1.update(slice);
    }
    Ok((sha1.finish(), hex::encode(sha512.finalize()), size))
}
