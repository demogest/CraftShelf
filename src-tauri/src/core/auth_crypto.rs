use crate::error::{AppError, AppResult};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;

const DPAPI_PREFIX: &str = "dpapi:v1:";
const KEYCHAIN_PREFIX: &str = "keychain:";
const SECRETSERVICE_PREFIX: &str = "secretservice:";
const LEGACY_PLAIN_PREFIX: &str = "plain:v1:";
const LEGACY_B64_PREFIX: &str = "b64:";

#[cfg(any(target_os = "macos", target_os = "linux", test))]
const CHUNK_MANIFEST_PREFIX: &str = "chunked:v1:";
#[cfg(any(target_os = "macos", target_os = "linux", test))]
const KEYRING_MAX_CHUNKS: usize = 1024;
#[cfg(any(target_os = "macos", test))]
const MACOS_KEYCHAIN_SERVICE: &str = "dev.craftshelf.credentials";
// Darwin's `/usr/bin/security -i` reads lines via fgets() with BUFSIZ (4096 bytes).
// Chunk Base64 payloads safely below that limit so large OAuth/JWT tokens never truncate.
#[cfg(any(target_os = "macos", test))]
const MACOS_CHUNK_SIZE: usize = 2000;
#[cfg(any(target_os = "linux", test))]
const LINUX_SECRET_APPLICATION: &str = "craftshelf";
#[cfg(any(target_os = "linux", test))]
const LINUX_SECRET_ATTR_KEY: &str = "credential_id";
// libsecret's `secret-tool store` silently truncates stdin past 8192 bytes.
// Chunk Base64 payloads safely below that limit and verify via readback after every write.
#[cfg(any(target_os = "linux", test))]
const LINUX_CHUNK_SIZE: usize = 4096;

#[cfg(target_os = "windows")]
const ENTROPY: &[u8] = b"CraftShelf.MSAuth.v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecryptError {
    /// Ciphertext could not be decrypted by the current OS user or keyring is unavailable.
    KeyUnavailable(String),
    /// Stored payload format or UTF-8 content is corrupted.
    Corrupted(String),
}

impl std::fmt::Display for DecryptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecryptError::KeyUnavailable(m) => write!(f, "{m}"),
            DecryptError::Corrupted(m) => write!(f, "{m}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SecretEnvelope<'a> {
    Dpapi(&'a str),
    Keychain(&'a str),
    SecretService(&'a str),
    LegacyPlaintext(&'a str),
    Unknown,
}

pub(crate) fn parse_secret_envelope(stored: &str) -> SecretEnvelope<'_> {
    if let Some(rest) = stored.strip_prefix(DPAPI_PREFIX) {
        SecretEnvelope::Dpapi(rest)
    } else if let Some(rest) = stored.strip_prefix(KEYCHAIN_PREFIX) {
        SecretEnvelope::Keychain(rest)
    } else if let Some(rest) = stored.strip_prefix(SECRETSERVICE_PREFIX) {
        SecretEnvelope::SecretService(rest)
    } else if let Some(rest) = stored.strip_prefix(LEGACY_PLAIN_PREFIX) {
        SecretEnvelope::LegacyPlaintext(rest)
    } else if let Some(rest) = stored.strip_prefix(LEGACY_B64_PREFIX) {
        SecretEnvelope::LegacyPlaintext(rest)
    } else {
        SecretEnvelope::Unknown
    }
}

pub(crate) fn validate_keyring_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn decode_keyring_payload(raw_stdout: &str) -> Result<String, DecryptError> {
    let trimmed = raw_stdout.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return Err(DecryptError::KeyUnavailable(
            "系统密钥环未返回凭证内容，请重新登录".into(),
        ));
    }
    let raw = BASE64
        .decode(trimmed)
        .map_err(|e| DecryptError::Corrupted(format!("密钥环凭证 Base64 解码失败: {e}")))?;
    String::from_utf8(raw)
        .map_err(|e| DecryptError::Corrupted(format!("密钥环凭证内容编码损坏: {e}")))
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn keyring_chunk_id(id: &str, index: usize) -> String {
    format!("{id}.chunk.{index}")
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn parse_chunk_manifest(raw: &str, backend_label: &str) -> Result<Option<usize>, DecryptError> {
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    let Some(count_str) = trimmed.strip_prefix(CHUNK_MANIFEST_PREFIX) else {
        return Ok(None);
    };
    let count = count_str
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| count_str.parse::<usize>().ok())
        .flatten()
        .filter(|&n| n > 0 && n <= KEYRING_MAX_CHUNKS)
        .ok_or_else(|| DecryptError::Corrupted(format!("{backend_label} 分片凭证清单损坏")))?;
    Ok(Some(count))
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn plan_keyring_chunks(encoded_b64: &str, chunk_size: usize) -> AppResult<Vec<&str>> {
    if encoded_b64.len() <= chunk_size {
        return Ok(Vec::new());
    }
    if encoded_b64.len() > chunk_size.saturating_mul(KEYRING_MAX_CHUNKS) {
        return Err(AppError::InvalidInput(
            "凭证数据过长，无法写入系统密钥环".into(),
        ));
    }
    Ok(encoded_b64
        .as_bytes()
        .chunks(chunk_size)
        .map(|chunk| std::str::from_utf8(chunk).expect("base64 is valid ascii"))
        .collect())
}

#[cfg(any(target_os = "macos", test))]
fn build_macos_add_script(id: &str, encoded_b64: &str) -> AppResult<(String, usize)> {
    let chunks = plan_keyring_chunks(encoded_b64, MACOS_CHUNK_SIZE)?;
    if chunks.is_empty() {
        return Ok((
            format!(
                "add-generic-password -U -s {MACOS_KEYCHAIN_SERVICE} -a {id} -w {encoded_b64}\n"
            ),
            0,
        ));
    }
    let count = chunks.len();
    let mut script = String::with_capacity(encoded_b64.len() + count * 96 + 96);
    // Write all chunk items before the manifest so interrupted writes never publish dangling refs.
    for (idx, chunk_str) in chunks.iter().enumerate() {
        let acct = keyring_chunk_id(id, idx);
        script.push_str(&format!(
            "add-generic-password -U -s {MACOS_KEYCHAIN_SERVICE} -a {acct} -w {chunk_str}\n"
        ));
    }
    script.push_str(&format!(
        "add-generic-password -U -s {MACOS_KEYCHAIN_SERVICE} -a {id} -w {CHUNK_MANIFEST_PREFIX}{count}\n"
    ));
    Ok((script, count))
}

#[cfg(any(target_os = "linux", test))]
fn lookup_chunked_with(
    id: &str,
    backend_label: &str,
    mut lookup_raw: impl FnMut(&str) -> Result<String, DecryptError>,
) -> Result<String, DecryptError> {
    let raw = lookup_raw(id)?;
    let Some(count) = parse_chunk_manifest(&raw, backend_label)? else {
        return decode_keyring_payload(&raw);
    };
    let mut joined = String::with_capacity(count * LINUX_CHUNK_SIZE);
    for idx in 0..count {
        let part = lookup_raw(&keyring_chunk_id(id, idx))?;
        joined.push_str(part.trim_end_matches(['\r', '\n']));
    }
    decode_keyring_payload(&joined)
}

#[cfg(any(target_os = "linux", test))]
fn cleanup_chunked_best_effort(
    id: &str,
    chunk_count: usize,
    mut clear_raw: impl FnMut(&str) -> AppResult<()>,
) {
    for idx in 0..chunk_count {
        let _ = clear_raw(&keyring_chunk_id(id, idx));
    }
    let _ = clear_raw(id);
}

#[cfg(any(target_os = "linux", test))]
fn delete_chunked_with(
    id: &str,
    backend_label: &str,
    mut lookup_raw: impl FnMut(&str) -> Result<String, DecryptError>,
    mut clear_raw: impl FnMut(&str) -> AppResult<()>,
) -> AppResult<()> {
    if let Ok(raw) = lookup_raw(id) {
        if let Ok(Some(count)) = parse_chunk_manifest(&raw, backend_label) {
            for idx in 0..count {
                clear_raw(&keyring_chunk_id(id, idx))?;
            }
        }
    }
    clear_raw(id)
}

#[cfg(any(target_os = "linux", test))]
fn store_linux_chunked_with(
    id: &str,
    plaintext: &str,
    mut store_raw: impl FnMut(&str, &str) -> AppResult<()>,
    mut lookup_raw: impl FnMut(&str) -> Result<String, DecryptError>,
    mut clear_raw: impl FnMut(&str) -> AppResult<()>,
) -> AppResult<()> {
    let encoded = BASE64.encode(plaintext.as_bytes());
    let chunks = plan_keyring_chunks(&encoded, LINUX_CHUNK_SIZE)?;
    let chunk_count = chunks.len();

    if chunk_count == 0 {
        if let Err(err) = store_raw(id, &encoded) {
            let _ = clear_raw(id);
            return Err(err);
        }
    } else {
        // Write all chunk items before the manifest so interrupted writes never publish dangling refs.
        for (idx, chunk_str) in chunks.iter().enumerate() {
            if let Err(err) = store_raw(&keyring_chunk_id(id, idx), chunk_str) {
                cleanup_chunked_best_effort(id, idx + 1, &mut clear_raw);
                return Err(err);
            }
        }
        let manifest = format!("{CHUNK_MANIFEST_PREFIX}{chunk_count}");
        if let Err(err) = store_raw(id, &manifest) {
            cleanup_chunked_best_effort(id, chunk_count, &mut clear_raw);
            return Err(err);
        }
    }

    match lookup_chunked_with(id, "Linux Secret Service", &mut lookup_raw) {
        Ok(readback) if readback == plaintext => Ok(()),
        Ok(_) => {
            cleanup_chunked_best_effort(id, chunk_count, &mut clear_raw);
            Err(AppError::Other(
                "Linux Secret Service 凭证校验不一致（可能被截断或损坏，拒绝明文降级）".into(),
            ))
        }
        Err(err) => {
            cleanup_chunked_best_effort(id, chunk_count, &mut clear_raw);
            Err(AppError::Other(format!(
                "Linux Secret Service 不可用或凭证回读失败（拒绝明文降级）: {err}"
            )))
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn new_keyring_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Encrypt / securely store a sensitive OAuth/Minecraft token or API key.
/// - Windows: DPAPI (`CryptProtectData`) -> `dpapi:v1:<b64>`
/// - macOS: System Keychain (`/usr/bin/security`) -> `keychain:<id>`
/// - Linux: Secret Service (`secret-tool`) -> `secretservice:<id>`
///
/// Fails closed if the OS keyring is unavailable; never falls back to plaintext storage.
pub fn encrypt_secret(plaintext: &str) -> AppResult<String> {
    #[cfg(target_os = "windows")]
    {
        let encrypted = dpapi_protect(plaintext.as_bytes())?;
        Ok(format!("{DPAPI_PREFIX}{}", BASE64.encode(encrypted)))
    }
    #[cfg(target_os = "macos")]
    {
        let id = new_keyring_id();
        macos_keychain_store(&id, plaintext)?;
        Ok(format!("{KEYCHAIN_PREFIX}{id}"))
    }
    #[cfg(target_os = "linux")]
    {
        let id = new_keyring_id();
        linux_secret_service_store(&id, plaintext)?;
        Ok(format!("{SECRETSERVICE_PREFIX}{id}"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = plaintext;
        Err(AppError::Other(
            "当前平台缺少受支持的系统安全密钥环，已拒绝以明文保存凭证".into(),
        ))
    }
}

/// Decrypt / retrieve a persisted token. Returns `DecryptError::KeyUnavailable` when the backing
/// OS key/keyring cannot be unlocked or does not match the current platform, and rejects legacy
/// plaintext (`plain:v1:` / `b64:`) payloads in fail-closed mode.
pub fn decrypt_secret(stored: &str) -> Result<String, DecryptError> {
    match parse_secret_envelope(stored) {
        SecretEnvelope::Dpapi(b64) => {
            let raw = BASE64
                .decode(b64)
                .map_err(|e| DecryptError::Corrupted(format!("凭证 Base64 解码失败: {e}")))?;
            #[cfg(target_os = "windows")]
            {
                let plain = dpapi_unprotect(&raw)?;
                String::from_utf8(plain)
                    .map_err(|e| DecryptError::Corrupted(format!("凭证内容编码损坏: {e}")))
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = raw;
                Err(DecryptError::KeyUnavailable(
                    "该凭证由 Windows 系统加密保护，当前平台无法解密，请重新登录".into(),
                ))
            }
        }
        SecretEnvelope::Keychain(id) => {
            if !validate_keyring_id(id) {
                return Err(DecryptError::Corrupted(
                    "macOS Keychain 凭证标识格式无效".into(),
                ));
            }
            #[cfg(target_os = "macos")]
            {
                macos_keychain_lookup(id)
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(DecryptError::KeyUnavailable(
                    "该凭证由 macOS 系统钥匙串保护，当前平台无法解密，请重新登录".into(),
                ))
            }
        }
        SecretEnvelope::SecretService(id) => {
            if !validate_keyring_id(id) {
                return Err(DecryptError::Corrupted(
                    "Linux Secret Service 凭证标识格式无效".into(),
                ));
            }
            #[cfg(target_os = "linux")]
            {
                linux_secret_service_lookup(id)
            }
            #[cfg(not(target_os = "linux"))]
            {
                Err(DecryptError::KeyUnavailable(
                    "该凭证由 Linux Secret Service 保护，当前平台无法解密，请重新登录".into(),
                ))
            }
        }
        SecretEnvelope::LegacyPlaintext(_) => Err(DecryptError::KeyUnavailable(
            "旧版明文 Base64 凭证格式已停用，出于安全原因请重新登录或重新配置密钥".into(),
        )),
        SecretEnvelope::Unknown => Err(DecryptError::Corrupted("无法识别的凭证加密格式".into())),
    }
}

/// Remove an external OS keyring item referenced by `stored`, if applicable on this platform.
pub fn delete_secret(stored: &str) -> AppResult<()> {
    match parse_secret_envelope(stored) {
        SecretEnvelope::Keychain(id) => {
            if !validate_keyring_id(id) {
                return Err(AppError::InvalidInput(
                    "macOS Keychain 凭证标识格式无效".into(),
                ));
            }
            #[cfg(target_os = "macos")]
            {
                macos_keychain_delete(id)?;
            }
            Ok(())
        }
        SecretEnvelope::SecretService(id) => {
            if !validate_keyring_id(id) {
                return Err(AppError::InvalidInput(
                    "Linux Secret Service 凭证标识格式无效".into(),
                ));
            }
            #[cfg(target_os = "linux")]
            {
                linux_secret_service_delete(id)?;
            }
            Ok(())
        }
        SecretEnvelope::Dpapi(_) | SecretEnvelope::LegacyPlaintext(_) | SecretEnvelope::Unknown => {
            Ok(())
        }
    }
}

/// Fast check whether an encrypted secret can be decrypted on the current OS user.
pub fn can_decrypt(stored: &str) -> bool {
    decrypt_secret(stored).is_ok()
}

#[cfg(target_os = "windows")]
fn dpapi_protect(data: &[u8]) -> AppResult<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut in_buf = data.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(in_buf.len())
            .map_err(|_| AppError::InvalidInput("凭证数据过长".into()))?,
        pbData: in_buf.as_mut_ptr(),
    };
    let mut entropy_buf = ENTROPY.to_vec();
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_buf.len() as u32,
        pbData: entropy_buf.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            &entropy_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        let err = std::io::Error::last_os_error();
        return Err(AppError::Other(format!(
            "Windows DPAPI 加密凭证失败: {err}"
        )));
    }
    let result = unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let vec = slice.to_vec();
        LocalFree(out_blob.pbData as _);
        vec
    };
    Ok(result)
}

#[cfg(target_os = "windows")]
fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, DecryptError> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut in_buf = data.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(in_buf.len())
            .map_err(|_| DecryptError::Corrupted("密文长度异常".into()))?,
        pbData: in_buf.as_mut_ptr(),
    };
    let mut entropy_buf = ENTROPY.to_vec();
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_buf.len() as u32,
        pbData: entropy_buf.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            &entropy_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        let err = std::io::Error::last_os_error();
        return Err(DecryptError::KeyUnavailable(format!(
            "当前系统用户无法解密本地微软凭证（可能来自其他电脑的便携目录）: {err}"
        )));
    }
    let result = unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let vec = slice.to_vec();
        LocalFree(out_blob.pbData as _);
        vec
    };
    Ok(result)
}

#[cfg(target_os = "macos")]
fn macos_keychain_store(id: &str, plaintext: &str) -> AppResult<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let encoded = BASE64.encode(plaintext.as_bytes());
    let (script, chunk_count) = build_macos_add_script(id, &encoded)?;
    let mut child = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::Other(format!("无法调用 macOS 系统钥匙串工具: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        if let Err(e) = stdin.write_all(script.as_bytes()) {
            let _ = child.kill();
            let _ = child.wait();
            macos_keychain_delete_with_chunks(id, chunk_count);
            return Err(AppError::Other(format!("写入 macOS 系统钥匙串失败: {e}")));
        }
    }
    let output = match child.wait_with_output() {
        Ok(out) => out,
        Err(e) => {
            macos_keychain_delete_with_chunks(id, chunk_count);
            return Err(AppError::Other(format!(
                "等待 macOS 系统钥匙串操作失败: {e}"
            )));
        }
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() || !stderr.trim().is_empty() {
        macos_keychain_delete_with_chunks(id, chunk_count);
        return Err(AppError::Other(format!(
            "macOS 系统钥匙串保存凭证失败（拒绝明文降级）: {}",
            stderr.trim()
        )));
    }
    // Verify via readback because `security -i` may exit 0 on certain inner errors.
    match macos_keychain_lookup(id) {
        Ok(readback) if readback == plaintext => Ok(()),
        Ok(_) => {
            macos_keychain_delete_with_chunks(id, chunk_count);
            Err(AppError::Other(
                "macOS 系统钥匙串凭证校验不一致（拒绝明文降级）".into(),
            ))
        }
        Err(err) => {
            macos_keychain_delete_with_chunks(id, chunk_count);
            Err(AppError::Other(format!(
                "macOS 系统钥匙串不可用或被锁定（拒绝明文降级）: {err}"
            )))
        }
    }
}

#[cfg(target_os = "macos")]
fn macos_raw_lookup(account: &str) -> Result<String, DecryptError> {
    use std::process::Command;

    let output = Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            MACOS_KEYCHAIN_SERVICE,
            "-a",
            account,
            "-w",
        ])
        .output()
        .map_err(|e| DecryptError::KeyUnavailable(format!("无法访问 macOS 系统钥匙串: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(DecryptError::KeyUnavailable(format!(
            "macOS 系统钥匙串未解锁或找不到凭证: {}",
            stderr.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(target_os = "macos")]
fn macos_keychain_lookup(id: &str) -> Result<String, DecryptError> {
    let raw = macos_raw_lookup(id)?;
    let Some(count) = parse_chunk_manifest(&raw, "macOS Keychain")? else {
        return decode_keyring_payload(&raw);
    };
    let mut joined = String::with_capacity(count * MACOS_CHUNK_SIZE);
    for idx in 0..count {
        let part = macos_raw_lookup(&keyring_chunk_id(id, idx))?;
        joined.push_str(part.trim_end_matches(['\r', '\n']));
    }
    decode_keyring_payload(&joined)
}

#[cfg(target_os = "macos")]
fn macos_delete_account(account: &str) -> AppResult<()> {
    use std::process::Command;

    let output = Command::new("/usr/bin/security")
        .args([
            "delete-generic-password",
            "-s",
            MACOS_KEYCHAIN_SERVICE,
            "-a",
            account,
        ])
        .output()
        .map_err(|e| AppError::Other(format!("无法访问 macOS 系统钥匙串: {e}")))?;
    // Exit status 44 corresponds to errSecItemNotFound.
    if !output.status.success() && output.status.code() != Some(44) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::Other(format!(
            "macOS 系统钥匙串删除凭证失败: {}",
            stderr.trim()
        )));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_keychain_delete_with_chunks(id: &str, chunk_count: usize) {
    for idx in 0..chunk_count {
        let _ = macos_delete_account(&keyring_chunk_id(id, idx));
    }
    let _ = macos_delete_account(id);
}

#[cfg(target_os = "macos")]
fn macos_keychain_delete(id: &str) -> AppResult<()> {
    if let Ok(raw) = macos_raw_lookup(id) {
        if let Ok(Some(count)) = parse_chunk_manifest(&raw, "macOS Keychain") {
            for idx in 0..count {
                macos_delete_account(&keyring_chunk_id(id, idx))?;
            }
        }
    }
    macos_delete_account(id)
}

#[cfg(target_os = "linux")]
fn linux_secret_tool_store_raw(attr_id: &str, value: &str) -> AppResult<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    if value.len() > LINUX_CHUNK_SIZE {
        return Err(AppError::InvalidInput(
            "Linux Secret Service 单片凭证超出安全长度限制".into(),
        ));
    }
    let mut child = Command::new("secret-tool")
        .args([
            "store",
            "--label=CraftShelf Credential",
            "application",
            LINUX_SECRET_APPLICATION,
            LINUX_SECRET_ATTR_KEY,
            attr_id,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            AppError::Other(format!(
                "无法调用 Linux Secret Service (secret-tool)，拒绝明文降级: {e}"
            ))
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        if let Err(e) = stdin.write_all(value.as_bytes()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AppError::Other(format!(
                "写入 Linux Secret Service 失败: {e}"
            )));
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| AppError::Other(format!("等待 Linux Secret Service 操作失败: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::Other(format!(
            "Linux Secret Service 保存凭证失败（拒绝明文降级）: {}",
            stderr.trim()
        )));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_secret_tool_lookup_raw(attr_id: &str) -> Result<String, DecryptError> {
    use std::process::Command;

    let output = Command::new("secret-tool")
        .args([
            "lookup",
            "application",
            LINUX_SECRET_APPLICATION,
            LINUX_SECRET_ATTR_KEY,
            attr_id,
        ])
        .output()
        .map_err(|e| {
            DecryptError::KeyUnavailable(format!(
                "无法调用 Linux Secret Service (secret-tool): {e}"
            ))
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(DecryptError::KeyUnavailable(format!(
            "Linux Secret Service 不可用或找不到凭证: {}",
            stderr.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(target_os = "linux")]
fn linux_secret_tool_clear_raw(attr_id: &str) -> AppResult<()> {
    use std::process::Command;

    let output = Command::new("secret-tool")
        .args([
            "clear",
            "application",
            LINUX_SECRET_APPLICATION,
            LINUX_SECRET_ATTR_KEY,
            attr_id,
        ])
        .output()
        .map_err(|e| {
            AppError::Other(format!("无法调用 Linux Secret Service (secret-tool): {e}"))
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::Other(format!(
            "Linux Secret Service 删除凭证失败: {}",
            stderr.trim()
        )));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_secret_service_store(id: &str, plaintext: &str) -> AppResult<()> {
    store_linux_chunked_with(
        id,
        plaintext,
        linux_secret_tool_store_raw,
        linux_secret_tool_lookup_raw,
        linux_secret_tool_clear_raw,
    )
}

#[cfg(target_os = "linux")]
fn linux_secret_service_lookup(id: &str) -> Result<String, DecryptError> {
    lookup_chunked_with(id, "Linux Secret Service", linux_secret_tool_lookup_raw)
}

#[cfg(target_os = "linux")]
fn linux_secret_service_delete(id: &str) -> AppResult<()> {
    delete_chunked_with(
        id,
        "Linux Secret Service",
        linux_secret_tool_lookup_raw,
        linux_secret_tool_clear_raw,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_secret_envelopes_and_rejects_unknown_prefixes() {
        assert_eq!(
            parse_secret_envelope("dpapi:v1:abc"),
            SecretEnvelope::Dpapi("abc")
        );
        assert_eq!(
            parse_secret_envelope("keychain:deadbeef01"),
            SecretEnvelope::Keychain("deadbeef01")
        );
        assert_eq!(
            parse_secret_envelope("secretservice:0123-abcd_ef"),
            SecretEnvelope::SecretService("0123-abcd_ef")
        );
        assert_eq!(
            parse_secret_envelope("plain:v1:c2VjcmV0"),
            SecretEnvelope::LegacyPlaintext("c2VjcmV0")
        );
        assert_eq!(
            parse_secret_envelope("b64:c2VjcmV0"),
            SecretEnvelope::LegacyPlaintext("c2VjcmV0")
        );
        assert_eq!(parse_secret_envelope(""), SecretEnvelope::Unknown);
        assert_eq!(
            parse_secret_envelope("other:v1:abc"),
            SecretEnvelope::Unknown
        );
    }

    #[test]
    fn validates_keyring_ids_strictly() {
        assert!(validate_keyring_id("0123456789abcdef0123456789abcdef"));
        assert!(validate_keyring_id("item-1_A"));
        assert!(!validate_keyring_id(""));
        assert!(!validate_keyring_id("bad id"));
        assert!(!validate_keyring_id("../escape"));
        assert!(!validate_keyring_id("id\"quoted"));
        assert!(!validate_keyring_id("id\nnewline"));
        assert!(!validate_keyring_id(&"a".repeat(129)));
    }

    #[test]
    fn legacy_plaintext_formats_fail_closed() {
        let plain_b64 = format!("plain:v1:{}", BASE64.encode(b"super-secret"));
        let raw_b64 = format!("b64:{}", BASE64.encode(b"super-secret"));
        assert!(matches!(
            decrypt_secret(&plain_b64),
            Err(DecryptError::KeyUnavailable(_))
        ));
        assert!(matches!(
            decrypt_secret(&raw_b64),
            Err(DecryptError::KeyUnavailable(_))
        ));
        assert!(!can_decrypt(&plain_b64));
        assert!(!can_decrypt(&raw_b64));
    }

    #[test]
    fn malformed_keyring_references_and_cross_platform_refs_fail_closed() {
        assert!(matches!(
            decrypt_secret("keychain:"),
            Err(DecryptError::Corrupted(_))
        ));
        assert!(matches!(
            decrypt_secret("keychain:../bad"),
            Err(DecryptError::Corrupted(_))
        ));
        assert!(matches!(
            decrypt_secret("secretservice:bad/id"),
            Err(DecryptError::Corrupted(_))
        ));
        assert!(delete_secret("keychain:../bad").is_err());
        assert!(delete_secret("secretservice:bad id").is_err());

        #[cfg(target_os = "windows")]
        {
            assert!(matches!(
                decrypt_secret("keychain:abcdef01"),
                Err(DecryptError::KeyUnavailable(_))
            ));
            assert!(matches!(
                decrypt_secret("secretservice:abcdef01"),
                Err(DecryptError::KeyUnavailable(_))
            ));
            assert!(delete_secret("keychain:abcdef01").is_ok());
            assert!(delete_secret("secretservice:abcdef01").is_ok());
        }
        #[cfg(not(target_os = "windows"))]
        {
            assert!(matches!(
                decrypt_secret("dpapi:v1:AAAA"),
                Err(DecryptError::KeyUnavailable(_))
            ));
        }
    }

    #[test]
    fn keyring_payload_and_macos_script_helpers_roundtrip() {
        let secret = "line1\nline2-你好-token";
        let encoded = BASE64.encode(secret.as_bytes());
        assert_eq!(
            decode_keyring_payload(&format!("{encoded}\n")).unwrap(),
            secret
        );
        assert_eq!(
            decode_keyring_payload(&format!("{encoded}\r\n")).unwrap(),
            secret
        );
        assert!(matches!(
            decode_keyring_payload("\n"),
            Err(DecryptError::KeyUnavailable(_))
        ));
        assert!(matches!(
            decode_keyring_payload("not-base64!!!"),
            Err(DecryptError::Corrupted(_))
        ));
        let (script, chunks) = build_macos_add_script("abc123", &encoded).unwrap();
        assert_eq!(chunks, 0);
        assert_eq!(
            script,
            format!("add-generic-password -U -s {MACOS_KEYCHAIN_SERVICE} -a abc123 -w {encoded}\n")
        );
        assert_eq!(
            parse_chunk_manifest(&encoded, "macOS Keychain").unwrap(),
            None
        );

        // Large payload must be chunked well below Darwin's 4096-byte `security -i` fgets buffer.
        let large_secret = "x".repeat(4000);
        let large_b64 = BASE64.encode(large_secret.as_bytes());
        assert!(large_b64.len() > MACOS_CHUNK_SIZE * 2);
        let (chunk_script, chunk_count) = build_macos_add_script("abc123", &large_b64).unwrap();
        assert_eq!(chunk_count, large_b64.len().div_ceil(MACOS_CHUNK_SIZE));
        let lines: Vec<&str> = chunk_script.lines().collect();
        assert_eq!(lines.len(), chunk_count + 1);
        assert!(lines.iter().all(|line| line.len() < 2200));
        let manifest = lines.last().unwrap().rsplit(" -w ").next().unwrap();
        assert_eq!(
            parse_chunk_manifest(manifest, "macOS Keychain").unwrap(),
            Some(chunk_count)
        );
        assert!(lines[..chunk_count]
            .iter()
            .enumerate()
            .all(|(i, l)| l.contains(&format!("-a abc123.chunk.{i} -w "))));
        let reassembled: String = lines[..chunk_count]
            .iter()
            .map(|l| l.rsplit(" -w ").next().unwrap())
            .collect();
        assert_eq!(decode_keyring_payload(&reassembled).unwrap(), large_secret);
        assert!(matches!(
            parse_chunk_manifest("chunked:v1:0", "macOS Keychain"),
            Err(DecryptError::Corrupted(_))
        ));
        assert!(matches!(
            parse_chunk_manifest("chunked:v1:+2", "macOS Keychain"),
            Err(DecryptError::Corrupted(_))
        ));
        assert!(matches!(
            parse_chunk_manifest("chunked:v1:99999", "macOS Keychain"),
            Err(DecryptError::Corrupted(_))
        ));
        assert!(build_macos_add_script(
            "abc123",
            &"A".repeat(MACOS_CHUNK_SIZE * KEYRING_MAX_CHUNKS + 1)
        )
        .is_err());
        assert_eq!(LINUX_SECRET_APPLICATION, "craftshelf");
        assert_eq!(LINUX_SECRET_ATTR_KEY, "credential_id");
    }

    #[test]
    fn linux_chunked_store_verifies_readback_and_cleans_up_on_truncation_or_failure() {
        use std::cell::RefCell;
        use std::collections::HashMap;
        let store: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
        let lookup = |k: &str| {
            store
                .borrow()
                .get(k)
                .cloned()
                .ok_or_else(|| DecryptError::KeyUnavailable("missing".into()))
        };
        let clear = |k: &str| {
            store.borrow_mut().remove(k);
            Ok(())
        };

        // Large payload (> 8192B raw and > 12000B base64) chunks below 4096B and roundtrips.
        let large_secret = "tok-你好-".repeat(1200);
        assert!(large_secret.len() > 8192);
        store_linux_chunked_with(
            "cred1",
            &large_secret,
            |k, v| {
                assert!(v.len() <= LINUX_CHUNK_SIZE);
                store.borrow_mut().insert(k.to_string(), format!("{v}\n"));
                Ok(())
            },
            lookup,
            clear,
        )
        .unwrap();
        let expected_chunks = BASE64
            .encode(large_secret.as_bytes())
            .len()
            .div_ceil(LINUX_CHUNK_SIZE);
        assert_eq!(
            store.borrow().get("cred1").map(String::as_str),
            Some(format!("chunked:v1:{expected_chunks}\n").as_str())
        );
        assert_eq!(
            lookup_chunked_with("cred1", "Linux Secret Service", lookup).unwrap(),
            large_secret
        );
        delete_chunked_with("cred1", "Linux Secret Service", lookup, clear).unwrap();
        assert!(store.borrow().is_empty());

        // Simulated silent truncation during write MUST be rejected and leave zero leftover entries.
        let trunc_err = store_linux_chunked_with(
            "cred2",
            &large_secret,
            |k, v| {
                let truncated: String = v.chars().take(128).collect();
                store.borrow_mut().insert(k.to_string(), truncated);
                Ok(())
            },
            lookup,
            clear,
        );
        assert!(trunc_err.is_err());
        assert!(store.borrow().is_empty());

        // Simulated mid-write failure on chunk 1 MUST clean up chunk 0 and manifest.
        let fail_err = store_linux_chunked_with(
            "cred3",
            &large_secret,
            |k, v| {
                if k == "cred3.chunk.1" {
                    return Err(AppError::Other("simulated dbus error".into()));
                }
                store.borrow_mut().insert(k.to_string(), v.to_string());
                Ok(())
            },
            lookup,
            clear,
        );
        assert!(fail_err.is_err());
        assert!(store.borrow().is_empty());

        // Oversized payload is rejected before writing anything.
        let mut wrote_any = false;
        let oversized = "a".repeat(LINUX_CHUNK_SIZE * KEYRING_MAX_CHUNKS);
        assert!(store_linux_chunked_with(
            "cred4",
            &oversized,
            |_, _| {
                wrote_any = true;
                Ok(())
            },
            |_| Err(DecryptError::KeyUnavailable("missing".into())),
            |_| Ok(()),
        )
        .is_err());
        assert!(!wrote_any);
    }
}
