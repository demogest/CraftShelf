use crate::db::Database;
use crate::error::AppResult;
use crate::models::AppConfig;
use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;

impl Database {
    pub fn get_setting(&self, key: &str) -> AppResult<Option<String>> {
        self.with_conn(|conn| {
            let val = conn
                .query_row(
                    "SELECT value FROM settings WHERE key = ?1",
                    params![key],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(val)
        })
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> AppResult<()> {
        self.set_settings_atomic(&[(key, value)])
    }

    /// Atomically update or delete multiple `settings` rows inside a single SQLite transaction.
    pub fn set_settings_atomic(&self, updates: &[(&str, Option<&str>)]) -> AppResult<()> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            for (key, value) in updates {
                match value {
                    Some(v) => {
                        tx.execute(
                            "INSERT INTO settings (key, value) VALUES (?1, ?2)
                             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                            params![key, v],
                        )?;
                    }
                    None => {
                        tx.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
                    }
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn get_config(&self, data_dir: &str) -> AppResult<AppConfig> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT key, value FROM settings WHERE key IN (
                    'game_mods_dir', 'active_preset_id', 'disabled_mode', 'theme',
                    'active_game_root_id', 'default_java_path', 'java_install_dir',
                    'download_mirror', 'curseforge_api_key_enc',
                    'onboarding_completed', 'protocol_prompt_dismissed',
                    'update_auto_check', 'update_channel', 'update_mirror_mode',
                    'update_custom_mirror_url', 'update_custom_fallback',
                    'update_ignored_version'
                )",
            )?;
            let mut map: HashMap<String, String> = HashMap::new();
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (k, v) = row?;
                map.insert(k, v);
            }
            let update_auto_check = !matches!(
                map.remove("update_auto_check").as_deref(),
                Some("0" | "false" | "FALSE")
            );
            let build_channel = crate::core::app_config::current_build_channel().to_string();
            let update_channel = match map.remove("update_channel").as_deref() {
                Some("ci" | "CI") => "ci".to_string(),
                Some("stable" | "STABLE") => "stable".to_string(),
                _ => build_channel.clone(),
            };
            let update_mirror_mode = match map.remove("update_mirror_mode").as_deref() {
                Some("official") => "official".to_string(),
                Some("custom") => "custom".to_string(),
                _ => "auto".to_string(),
            };
            let update_custom_mirror_url = map
                .remove("update_custom_mirror_url")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let update_custom_fallback = !matches!(
                map.remove("update_custom_fallback").as_deref(),
                Some("0" | "false" | "FALSE")
            );
            let update_ignored_version = map
                .remove("update_ignored_version")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            Ok(AppConfig {
                game_mods_dir: map.remove("game_mods_dir"),
                active_preset_id: map.remove("active_preset_id"),
                disabled_mode: map
                    .remove("disabled_mode")
                    .unwrap_or_else(|| "omit".to_string()),
                theme: match map.remove("theme").as_deref() {
                    Some("dark") => "dark".to_string(),
                    Some("light") => "light".to_string(),
                    _ => "system".to_string(),
                },
                data_dir: data_dir.to_string(),
                active_game_root_id: map.remove("active_game_root_id"),
                default_java_path: map.remove("default_java_path").map(|raw| {
                    let resolved = crate::core::env_detector::resolve_managed_path(
                        std::path::Path::new(data_dir),
                        &raw,
                    );
                    crate::core::env_detector::display_path(&resolved)
                }),
                java_install_dir: map.remove("java_install_dir"),
                download_mirror: map
                    .remove("download_mirror")
                    .unwrap_or_else(|| "bmclapi".to_string()),
                has_curseforge_api_key: map
                    .remove("curseforge_api_key_enc")
                    .is_some_and(|v| crate::core::auth_crypto::can_decrypt(&v)),
                protocol_prompt_dismissed: matches!(
                    map.remove("protocol_prompt_dismissed").as_deref(),
                    Some("true" | "1")
                ),
                onboarding_completed: matches!(
                    map.remove("onboarding_completed").as_deref(),
                    Some("1" | "true")
                ),
                app_version: crate::core::app_config::current_app_version().to_string(),
                build_channel,
                build_commit: crate::core::app_config::current_build_commit().map(str::to_string),
                install_kind: crate::core::app_updater::detect_current_install_kind()
                    .as_str()
                    .to_string(),
                update_auto_check,
                update_channel,
                update_mirror_mode,
                update_custom_mirror_url,
                update_custom_fallback,
                update_ignored_version,
            })
        })
    }
}
