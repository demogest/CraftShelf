use crate::error::{AppError, AppResult};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;

const DPAPI_PREFIX: &str = "dpapi:v1:";
const FALLBACK_PREFIX: &str = "plain:v1:";

#[cfg(target_os = "windows")]
const ENTROPY: &[u8] = b"CraftShelf.MSAuth.v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecryptError {
    /// Ciphertext could not be decrypted by the current OS user (e.g., copied portable folder from another PC).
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

/// Encrypt a sensitive OAuth/Minecraft token for local database persistence.
/// Uses Windows DPAPI (`CryptProtectData`) on Windows so tokens are bound to the current OS user.
pub fn encrypt_secret(plaintext: &str) -> AppResult<String> {
    #[cfg(target_os = "windows")]
    {
        let encrypted = dpapi_protect(plaintext.as_bytes())?;
        Ok(format!("{DPAPI_PREFIX}{}", BASE64.encode(encrypted)))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(format!(
            "{FALLBACK_PREFIX}{}",
            BASE64.encode(plaintext.as_bytes())
        ))
    }
}

/// Decrypt a persisted token. Returns `DecryptError::KeyUnavailable` when a DPAPI blob cannot be
/// unlocked on this machine/user so callers can gracefully prompt re-login.
pub fn decrypt_secret(stored: &str) -> Result<String, DecryptError> {
    if let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) {
        let raw = BASE64
            .decode(b64)
            .map_err(|e| DecryptError::Corrupted(format!("凭证 Base64 解码失败: {e}")))?;
        #[cfg(target_os = "windows")]
        {
            let plain = dpapi_unprotect(&raw)?;
            return String::from_utf8(plain)
                .map_err(|e| DecryptError::Corrupted(format!("凭证内容编码损坏: {e}")));
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = raw;
            return Err(DecryptError::KeyUnavailable(
                "该凭证由 Windows 系统加密保护，当前平台无法解密，请重新登录".into(),
            ));
        }
    }

    if let Some(b64) = stored.strip_prefix(FALLBACK_PREFIX) {
        let raw = BASE64
            .decode(b64)
            .map_err(|e| DecryptError::Corrupted(format!("凭证 Base64 解码失败: {e}")))?;
        return String::from_utf8(raw)
            .map_err(|e| DecryptError::Corrupted(format!("凭证内容编码损坏: {e}")));
    }

    Err(DecryptError::Corrupted("无法识别的凭证加密格式".into()))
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
        return Err(AppError::Other(format!("Windows DPAPI 加密凭证失败: {err}")));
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
