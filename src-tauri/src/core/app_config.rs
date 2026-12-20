use crate::core::auth_crypto;
use crate::db::Database;
use crate::error::AppResult;

/// Application version synchronized from `Cargo.toml` at compile time.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Optional compile-time override version injected by CI builds (e.g. `0.3.2-ci.4.g8c15813`).
const BUILTIN_BUILD_VERSION: Option<&str> = option_env!("CRAFTSHELF_BUILD_VERSION");
/// Optional compile-time build channel (`"stable"` | `"ci"`).
const BUILTIN_BUILD_CHANNEL: Option<&str> = option_env!("CRAFTSHELF_BUILD_CHANNEL");
/// Optional compile-time short Git commit SHA injected by CI builds.
const BUILTIN_BUILD_COMMIT: Option<&str> = option_env!("CRAFTSHELF_BUILD_COMMIT");

/// Effective running CraftShelf version (prefers CI compile-time SemVer override when present).
pub fn current_app_version() -> &'static str {
    BUILTIN_BUILD_VERSION
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(APP_VERSION)
}

/// Effective channel this binary was built for (`"ci"` or `"stable"`).
pub fn current_build_channel() -> &'static str {
    match BUILTIN_BUILD_CHANNEL.map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("ci") => "ci",
        _ => "stable",
    }
}

/// Optional short commit SHA embedded in CI builds.
pub fn current_build_commit() -> Option<&'static str> {
    BUILTIN_BUILD_COMMIT
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Shared HTTP User-Agent strings derived from the Cargo package version.
pub const HTTP_USER_AGENT: &str = concat!(
    "CraftShelf/",
    env!("CARGO_PKG_VERSION"),
    " (Minecraft Mod & Version Manager)"
);
pub const HTTP_USER_AGENT_LAUNCHER: &str = concat!(
    "CraftShelf/",
    env!("CARGO_PKG_VERSION"),
    " (Minecraft Launcher)"
);
pub const HTTP_USER_AGENT_JAVA: &str = concat!(
    "CraftShelf/",
    env!("CARGO_PKG_VERSION"),
    " (Java Runtime Manager)"
);

/// Settings key for DPAPI-protected CurseForge API key storage.
pub const SETTING_CURSEFORGE_API_KEY_ENC: &str = "curseforge_api_key_enc";
/// Legacy plaintext settings key migrated automatically to `SETTING_CURSEFORGE_API_KEY_ENC`.
pub const SETTING_CURSEFORGE_API_KEY_LEGACY: &str = "curseforge_api_key";

/// Optional compile-time feature gate for Microsoft Official Login.
/// Defaults to disabled (`false`) unless explicitly enabled via `CRAFTSHELF_MS_AUTH_ENABLED=true|1`.
const BUILTIN_MS_AUTH_ENABLED: Option<&str> = option_env!("CRAFTSHELF_MS_AUTH_ENABLED");

/// Optional compile-time Azure Entra ID Application (Client) ID injected via `CRAFTSHELF_MS_CLIENT_ID`
/// (loaded from local `scripts/.env.local.ps1` or CI repository variables/secrets).
/// Note: An OAuth 2.0 Client ID is a public client identifier (RFC 6749 §2.2), not a secret;
/// keeping it out of public source decouples official builds from community builds.
const BUILTIN_MS_CLIENT_ID: Option<&str> = option_env!("CRAFTSHELF_MS_CLIENT_ID");

/// Parse a boolean build flag (`"1"` or case-insensitive `"true"`).
pub fn parse_bool_flag(raw: Option<&str>) -> bool {
    raw.map(str::trim)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Whether Microsoft Official Login is enabled in this build.
pub fn ms_auth_enabled() -> bool {
    parse_bool_flag(BUILTIN_MS_AUTH_ENABLED)
}

/// Compile-time built-in Microsoft Entra ID Application Client ID (if provided at build time).
pub fn builtin_ms_client_id() -> Option<&'static str> {
    BUILTIN_MS_CLIENT_ID
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Atomically encrypt and persist the user's CurseForge API key (or clear both encrypted & legacy keys).
pub fn set_curseforge_api_key(db: &Database, api_key: Option<&str>) -> AppResult<()> {
    let previous = db.get_setting(SETTING_CURSEFORGE_API_KEY_ENC)?;
    let new_encrypted = match api_key.map(str::trim).filter(|s| !s.is_empty()) {
        Some(plain) => {
            let encrypted = auth_crypto::encrypt_secret(plain)?;
            db.set_settings_atomic(&[
                (SETTING_CURSEFORGE_API_KEY_ENC, Some(&encrypted)),
                (SETTING_CURSEFORGE_API_KEY_LEGACY, None),
            ])?;
            Some(encrypted)
        }
        None => {
            db.set_settings_atomic(&[
                (SETTING_CURSEFORGE_API_KEY_ENC, None),
                (SETTING_CURSEFORGE_API_KEY_LEGACY, None),
            ])?;
            None
        }
    };
    if let Some(old) = previous.as_deref() {
        if new_encrypted.as_deref() != Some(old) {
            let _ = auth_crypto::delete_secret(old);
        }
    }
    Ok(())
}

/// Read the decrypted CurseForge API key for backend HTTP requests.
/// Automatically migrates any legacy plaintext key into encrypted storage inside a single transaction.
pub fn get_curseforge_api_key(db: &Database) -> AppResult<Option<String>> {
    if let Some(enc) = db.get_setting(SETTING_CURSEFORGE_API_KEY_ENC)? {
        if !enc.trim().is_empty() {
            if let Ok(plain) = auth_crypto::decrypt_secret(&enc) {
                if !plain.trim().is_empty() {
                    return Ok(Some(plain));
                }
            }
        }
    }

    if let Some(legacy) = db.get_setting(SETTING_CURSEFORGE_API_KEY_LEGACY)? {
        let trimmed = legacy.trim();
        if trimmed.is_empty() {
            db.set_setting(SETTING_CURSEFORGE_API_KEY_LEGACY, None)?;
            return Ok(None);
        }
        set_curseforge_api_key(db, Some(trimmed))?;
        return Ok(Some(trimmed.to_string()));
    }

    Ok(None)
}

/// One-time startup migration for legacy plaintext CurseForge API keys.
/// Only removes the legacy key when a decryptable encrypted key already exists or after atomic encryption succeeds.
pub fn migrate_legacy_curseforge_key(db: &Database) -> AppResult<()> {
    let Some(legacy) = db.get_setting(SETTING_CURSEFORGE_API_KEY_LEGACY)? else {
        return Ok(());
    };
    let trimmed = legacy.trim();
    if trimmed.is_empty() {
        db.set_setting(SETTING_CURSEFORGE_API_KEY_LEGACY, None)?;
        return Ok(());
    }
    let has_valid_enc = db
        .get_setting(SETTING_CURSEFORGE_API_KEY_ENC)?
        .is_some_and(|v| !v.trim().is_empty() && auth_crypto::can_decrypt(&v));
    if has_valid_enc {
        db.set_setting(SETTING_CURSEFORGE_API_KEY_LEGACY, None)?;
        return Ok(());
    }
    set_curseforge_api_key(db, Some(trimmed))
}
