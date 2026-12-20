use crate::core::auth_crypto;
use crate::core::modpack::hash::FileHashes;
use crate::core::yggdrasil_auth::{normalize_api_url, YggdrasilAuthResult};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    AccountRecord, AppConfig, CreatePresetInput, ModDependency, ModInfo, ModLoader, PresetModItem,
    PresetSummary, UpdatePresetInput,
};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;
use uuid::Uuid;

fn account_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AccountRecord> {
    Ok(AccountRecord {
        id: row.get("id")?,
        account_type: row.get("account_type")?,
        username: row.get("username")?,
        uuid: row.get("uuid")?,
        xuid: row.get("xuid")?,
        ms_refresh_token_enc: row.get("ms_refresh_token_enc")?,
        mc_access_token_enc: row.get("mc_access_token_enc")?,
        mc_token_expires_at: row.get("mc_token_expires_at")?,
        skin_url: row.get("skin_url")?,
        has_avatar: row.get("has_avatar")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        last_used_at: row.get("last_used_at")?,
        auth_server_url: row.get("auth_server_url")?,
        auth_server_name: row.get("auth_server_name")?,
        client_token_enc: row.get("client_token_enc")?,
        prefetched_meta_b64: row.get("prefetched_meta_b64")?,
    })
}

#[cfg(test)]
#[test]
fn yggdrasil_upsert_scopes_uuid_to_server_and_rejects_stale_refresh() -> AppResult<()> {
    let db = Database::open(std::path::Path::new(":memory:"))?;
    let mut session = YggdrasilAuthResult {
        api_root: "https://one.example/".into(),
        access_token_enc: auth_crypto::encrypt_secret("first")?,
        client_token: "client".into(),
        selected_profile: Some(crate::core::yggdrasil_auth::YggdrasilProfile {
            id: "123456781234123412341234567890ab".into(),
            uuid_dashed: "12345678-1234-1234-1234-1234567890ab".into(),
            name: "Alex".into(),
        }),
        available_profiles: vec![],
        user_id: None,
    };
    let old = db.upsert_yggdrasil_account(&session, "One", None)?;
    session.access_token_enc = auth_crypto::encrypt_secret("second")?;
    let updated = db.upsert_yggdrasil_account(&session, "Renamed", Some("e30="))?;
    assert_eq!(old.id, updated.id);
    assert_eq!(updated.auth_server_name.as_deref(), Some("Renamed"));
    assert!(db.update_yggdrasil_tokens(&old, &session).is_err());
    session.api_root = "https://two.example/".into();
    let other = db.upsert_yggdrasil_account(&session, "Two", None)?;
    assert_ne!(other.id, updated.id);
    assert_eq!(db.list_account_records()?.len(), 2);
    db.delete_account(&other.id)?;
    assert_eq!(db.get_active_account_id()?, Some(updated.id));
    assert!(db.update_yggdrasil_tokens(&other, &session).is_err());
    Ok(())
}

fn normalize_game_root_path(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    #[cfg(target_os = "windows")]
    {
        s = s.replace('/', "\\");
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
    }
    s
}

fn strip_disabled_suffix(file_name: &str) -> String {
    if file_name.len() >= 9 {
        let split = file_name.len() - 9;
        if file_name.is_char_boundary(split)
            && file_name[split..].eq_ignore_ascii_case(".disabled")
        {
            return file_name[..split].to_string();
        }
    }
    file_name.to_string()
}

impl Database {
    pub fn get_setting(&self, key: &str) -> AppResult<Option<String>> {
        self.with_conn(|conn| {
            let val = conn
                .query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| {
                    r.get(0)
                })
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
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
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

    pub fn list_saved_game_roots(&self) -> AppResult<Vec<crate::models::GameRoot>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, path, launcher_type, auto_detected
                 FROM game_roots
                 ORDER BY auto_detected DESC, created_at ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(crate::models::GameRoot {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    path: r.get(2)?,
                    launcher_type: r.get(3)?,
                    version_count: 0,
                    auto_detected: r.get::<_, i64>(4)? != 0,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn upsert_game_root(
        &self,
        name: &str,
        path: &str,
        launcher_type: &str,
        auto_detected: bool,
    ) -> AppResult<crate::models::GameRoot> {
        let norm_path = normalize_game_root_path(path);
        if norm_path.is_empty() {
            return Err(AppError::InvalidInput("游戏目录路径不能为空".into()));
        }
        let now = Utc::now().to_rfc3339();
        let new_id = Uuid::new_v4().to_string();
        let trimmed_name = name.trim();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let existing_id: Option<String> = {
                #[cfg(target_os = "windows")]
                {
                    tx.query_row(
                        "SELECT id FROM game_roots
                         WHERE LOWER(RTRIM(REPLACE(path, '/', '\\'), '\\')) = LOWER(RTRIM(?1, '\\'))
                         LIMIT 1",
                        params![norm_path],
                        |r| r.get(0),
                    )
                    .optional()?
                }
                #[cfg(not(target_os = "windows"))]
                {
                    tx.query_row(
                        "SELECT id FROM game_roots WHERE RTRIM(path, '/') = RTRIM(?1, '/') LIMIT 1",
                        params![norm_path],
                        |r| r.get(0),
                    )
                    .optional()?
                }
            };

            let final_id = if let Some(eid) = existing_id {
                tx.execute(
                    "UPDATE game_roots
                     SET name = CASE WHEN auto_detected = 1 THEN ?1 ELSE name END,
                         launcher_type = ?2
                     WHERE id = ?3",
                    params![trimmed_name, launcher_type, eid],
                )?;
                eid
            } else {
                tx.execute(
                    "INSERT INTO game_roots (id, name, path, launcher_type, auto_detected, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        new_id,
                        trimmed_name,
                        norm_path,
                        launcher_type,
                        if auto_detected { 1i64 } else { 0i64 },
                        now
                    ],
                )?;
                new_id
            };

            let row = tx.query_row(
                "SELECT id, name, path, launcher_type, auto_detected FROM game_roots WHERE id = ?1",
                params![final_id],
                |r| {
                    Ok(crate::models::GameRoot {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        path: r.get(2)?,
                        launcher_type: r.get(3)?,
                        version_count: 0,
                        auto_detected: r.get::<_, i64>(4)? != 0,
                    })
                },
            )?;
            tx.commit()?;
            Ok(row)
        })
    }

    pub fn delete_game_root(&self, root_id: &str) -> AppResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM game_roots WHERE id = ?1", params![root_id])?;
            tx.execute(
                "DELETE FROM settings WHERE key = 'active_game_root_id' AND value = ?1",
                params![root_id],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn list_custom_javas(&self) -> AppResult<Vec<String>> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT path FROM custom_javas ORDER BY added_at ASC")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
    }

    pub fn add_custom_java(&self, path: &str) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO custom_javas (path, added_at) VALUES (?1, ?2)",
                params![path.trim(), now],
            )?;
            Ok(())
        })
    }

    pub fn remove_custom_java(&self, path: &str) -> AppResult<()> {
        let trimmed = path.trim();
        self.with_conn(|conn| {
            conn.execute("DELETE FROM custom_javas WHERE path = ?1", params![trimmed])?;
            Ok(())
        })
    }

    pub fn list_managed_javas(&self) -> AppResult<Vec<crate::models::ManagedJavaRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, major_version, full_version, image_type, arch, vendor,
                        install_dir, java_exe_path, installed_at
                 FROM managed_javas
                 ORDER BY major_version DESC, installed_at DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(crate::models::ManagedJavaRecord {
                    id: r.get(0)?,
                    major_version: r.get::<_, u32>(1)?,
                    full_version: r.get(2)?,
                    image_type: r.get(3)?,
                    arch: r.get(4)?,
                    vendor: r.get(5)?,
                    install_dir: r.get(6)?,
                    java_exe_path: r.get(7)?,
                    installed_at: r.get(8)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn upsert_managed_java(&self, rec: &crate::models::ManagedJavaRecord) -> AppResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO managed_javas (
                    id, major_version, full_version, image_type, arch, vendor,
                    install_dir, java_exe_path, installed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(install_dir) DO UPDATE SET
                    id = excluded.id,
                    major_version = excluded.major_version,
                    full_version = excluded.full_version,
                    image_type = excluded.image_type,
                    arch = excluded.arch,
                    vendor = excluded.vendor,
                    java_exe_path = excluded.java_exe_path,
                    installed_at = excluded.installed_at",
                params![
                    rec.id,
                    rec.major_version,
                    rec.full_version,
                    rec.image_type,
                    rec.arch,
                    rec.vendor,
                    rec.install_dir,
                    rec.java_exe_path,
                    rec.installed_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn find_managed_java_by_id(
        &self,
        id: &str,
    ) -> AppResult<Option<crate::models::ManagedJavaRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, major_version, full_version, image_type, arch, vendor,
                            install_dir, java_exe_path, installed_at
                     FROM managed_javas WHERE id = ?1 LIMIT 1",
                    params![id],
                    |r| {
                        Ok(crate::models::ManagedJavaRecord {
                            id: r.get(0)?,
                            major_version: r.get::<_, u32>(1)?,
                            full_version: r.get(2)?,
                            image_type: r.get(3)?,
                            arch: r.get(4)?,
                            vendor: r.get(5)?,
                            install_dir: r.get(6)?,
                            java_exe_path: r.get(7)?,
                            installed_at: r.get(8)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn delete_managed_java_by_id(&self, id: &str) -> AppResult<usize> {
        self.with_conn(|conn| {
            let n = conn.execute("DELETE FROM managed_javas WHERE id = ?1", params![id])?;
            Ok(n)
        })
    }

    pub fn delete_managed_java_by_install_dir(&self, stored_dir: &str) -> AppResult<usize> {
        self.with_conn(|conn| {
            let n = conn.execute(
                "DELETE FROM managed_javas WHERE install_dir = ?1",
                params![stored_dir],
            )?;
            Ok(n)
        })
    }

    pub fn get_mod_hashes(&self, hash: &str) -> AppResult<Option<FileHashes>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT sha512,sha1,md5,murmur2,file_size FROM mod_hashes WHERE sha256=?1
             AND length(sha512)=128 AND length(sha1)=40 AND length(md5)=32
             AND murmur2 BETWEEN 0 AND 4294967295 AND file_size>=0",
                    [hash],
                    |r| {
                        Ok(FileHashes {
                            sha256: hash.to_owned(),
                            sha512: r.get(0)?,
                            sha1: r.get(1)?,
                            md5: r.get(2)?,
                            curseforge_murmur2: r.get(3)?,
                            size: r.get::<_, i64>(4)? as u64,
                        })
                    },
                )
                .optional()?)
        })
    }

    pub fn upsert_mod_hashes(&self, h: &FileHashes) -> AppResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO mod_hashes
                (sha256,sha512,sha1,md5,murmur2,file_size,computed_at) VALUES(?,?,?,?,?,?,?)",
                params![
                    h.sha256,
                    h.sha512,
                    h.sha1,
                    h.md5,
                    h.curseforge_murmur2,
                    h.size as i64,
                    Utc::now().to_rfc3339()
                ],
            )?;
            Ok(())
        })
    }

    pub fn upsert_mod_source(
        &self,
        hash: &str,
        source: &str,
        project: &str,
        version: &str,
    ) -> AppResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO mod_sources(mod_hash,source,project_id,version_id,file_id,updated_at)
                VALUES(?,?,?,?,?,?) ON CONFLICT(mod_hash,source) DO UPDATE SET
                project_id=excluded.project_id, version_id=excluded.version_id,
                file_id=excluded.file_id, updated_at=excluded.updated_at",
                params![
                    hash,
                    source,
                    project,
                    (source == "modrinth").then_some(version),
                    (source == "curseforge").then_some(version),
                    Utc::now().to_rfc3339()
                ],
            )?;
            Ok(())
        })
    }

    pub fn upsert_mod(&self, info: &ModInfo) -> AppResult<()> {
        let authors_json = serde_json::to_string(&info.authors)?;
        let deps_json = serde_json::to_string(&info.dependencies)?;
        let supported_loaders_json = serde_json::to_string(&info.supported_loaders)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO mods (
                    hash, mod_id, name, version, description, authors_json, loader,
                    mc_version, license, homepage, sources, file_size,
                    default_file_name, has_icon, dependencies_json, supported_loaders_json, imported_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                ON CONFLICT(hash) DO UPDATE SET
                    mod_id = excluded.mod_id,
                    name = excluded.name,
                    version = excluded.version,
                    description = excluded.description,
                    authors_json = excluded.authors_json,
                    loader = excluded.loader,
                    mc_version = excluded.mc_version,
                    license = excluded.license,
                    homepage = excluded.homepage,
                    sources = excluded.sources,
                    has_icon = MAX(mods.has_icon, excluded.has_icon),
                    dependencies_json = excluded.dependencies_json,
                    supported_loaders_json = excluded.supported_loaders_json",
                params![
                    info.hash,
                    info.mod_id,
                    info.name,
                    info.version,
                    info.description,
                    authors_json,
                    info.loader.as_str(),
                    info.mc_version,
                    info.license,
                    info.homepage,
                    info.sources,
                    info.file_size as i64,
                    info.default_file_name,
                    if info.has_icon { 1i64 } else { 0i64 },
                    deps_json,
                    supported_loaders_json,
                    info.imported_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn mod_exists(&self, hash: &str) -> AppResult<bool> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(1) FROM mods WHERE hash = ?1",
                params![hash],
                |r| r.get(0),
            )?;
            Ok(count > 0)
        })
    }

    pub fn get_all_mods(&self) -> AppResult<Vec<ModInfo>> {
        self.with_conn(|conn| {
            let mut preset_map: HashMap<String, Vec<String>> = HashMap::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT pm.mod_hash, p.name
                     FROM preset_mods pm
                     JOIN presets p ON p.id = pm.preset_id
                     ORDER BY p.name ASC",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (hash, pname) = row?;
                    preset_map.entry(hash).or_default().push(pname);
                }
            }

            let mut stmt = conn.prepare(
                "SELECT hash, mod_id, name, version, description, authors_json, loader,
                        mc_version, license, homepage, sources, file_size,
                        default_file_name, has_icon, dependencies_json, imported_at,
                        supported_loaders_json
                 FROM mods
                 ORDER BY LOWER(name) ASC",
            )?;

            let rows = stmt.query_map([], |r| {
                let hash: String = r.get(0)?;
                let authors_str: String = r.get(5)?;
                let loader_str: String = r.get(6)?;
                let deps_str: String = r.get(14)?;
                let loaders_str: String = r.get(16)?;
                let authors: Vec<String> = serde_json::from_str(&authors_str).unwrap_or_default();
                let dependencies: Vec<ModDependency> =
                    serde_json::from_str(&deps_str).unwrap_or_default();
                let supported_loaders: Vec<ModLoader> =
                    serde_json::from_str(&loaders_str).unwrap_or_default();
                let preset_names = preset_map.get(&hash).cloned().unwrap_or_default();
                Ok(ModInfo {
                    preset_count: preset_names.len(),
                    preset_names,
                    hash,
                    mod_id: r.get(1)?,
                    name: r.get(2)?,
                    version: r.get(3)?,
                    description: r.get(4)?,
                    authors,
                    loader: ModLoader::from_str_lossy(&loader_str),
                    supported_loaders,
                    mc_version: r.get(7)?,
                    license: r.get(8)?,
                    homepage: r.get(9)?,
                    sources: r.get(10)?,
                    file_size: r.get::<_, i64>(11)? as u64,
                    default_file_name: r.get(12)?,
                    has_icon: r.get::<_, i64>(13)? != 0,
                    dependencies,
                    imported_at: r.get(15)?,
                })
            })?;

            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn create_preset(&self, input: &CreatePresetInput) -> AppResult<PresetSummary> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("预设名称不能为空".into()));
        }
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let accent = if input.accent_color.trim().is_empty() {
            "#10B981".to_string()
        } else {
            input.accent_color.trim().to_string()
        };
        let loader = if input.loader.trim().is_empty() {
            "mixed".to_string()
        } else {
            input.loader.trim().to_lowercase()
        };
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO presets (id, name, description, mc_version, loader, accent_color, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    name,
                    input.description.trim(),
                    input.mc_version.trim(),
                    loader,
                    accent,
                    now,
                    now
                ],
            )?;
            Ok(())
        })?;
        self.get_preset_summary(&id)
    }

    pub fn update_preset(&self, input: &UpdatePresetInput) -> AppResult<PresetSummary> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("预设名称不能为空".into()));
        }
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let affected = conn.execute(
                "UPDATE presets SET name = ?1, description = ?2, mc_version = ?3, loader = ?4, accent_color = ?5, updated_at = ?6
                 WHERE id = ?7",
                params![
                    name,
                    input.description.trim(),
                    input.mc_version.trim(),
                    input.loader.trim().to_lowercase(),
                    input.accent_color.trim(),
                    now,
                    input.id
                ],
            )?;
            if affected == 0 {
                return Err(AppError::NotFound(format!("未找到预设: {}", input.id)));
            }
            Ok(())
        })?;
        self.get_preset_summary(&input.id)
    }

    pub fn delete_preset(&self, preset_id: &str) -> AppResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let affected = tx.execute("DELETE FROM presets WHERE id = ?1", params![preset_id])?;
            if affected == 0 {
                return Err(AppError::NotFound(format!("未找到预设: {preset_id}")));
            }
            tx.execute(
                "DELETE FROM settings WHERE key = 'active_preset_id' AND value = ?1",
                params![preset_id],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn clone_preset(&self, source_id: &str, new_name: &str) -> AppResult<PresetSummary> {
        let source = self.get_preset_summary(source_id)?;
        let final_name = if new_name.trim().is_empty() {
            format!("{} (副本)", source.name)
        } else {
            new_name.trim().to_string()
        };
        let new_id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO presets (id, name, description, mc_version, loader, accent_color, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    new_id,
                    final_name,
                    source.description,
                    source.mc_version,
                    source.loader,
                    source.accent_color,
                    now,
                    now
                ],
            )?;
            tx.execute(
                "INSERT INTO preset_mods (preset_id, mod_hash, file_name, enabled, added_at)
                 SELECT ?1, mod_hash, file_name, enabled, ?2
                 FROM preset_mods WHERE preset_id = ?3",
                params![new_id, now, source_id],
            )?;
            tx.commit()?;
            Ok(())
        })?;
        self.get_preset_summary(&new_id)
    }

    pub fn list_presets(&self) -> AppResult<Vec<PresetSummary>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT p.id, p.name, p.description, p.mc_version, p.loader, p.accent_color,
                        p.created_at, p.updated_at,
                        COUNT(pm.mod_hash) AS total_mods,
                        COALESCE(SUM(CASE WHEN pm.enabled = 1 THEN 1 ELSE 0 END), 0) AS enabled_mods,
                        COALESCE(SUM(m.file_size), 0) AS total_size
                 FROM presets p
                 LEFT JOIN preset_mods pm ON pm.preset_id = p.id
                 LEFT JOIN mods m ON m.hash = pm.mod_hash
                 GROUP BY p.id
                 ORDER BY p.created_at ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(PresetSummary {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    mc_version: r.get(3)?,
                    loader: r.get(4)?,
                    accent_color: r.get(5)?,
                    created_at: r.get(6)?,
                    updated_at: r.get(7)?,
                    total_mods: r.get::<_, i64>(8)? as usize,
                    enabled_mods: r.get::<_, i64>(9)? as usize,
                    total_size: r.get::<_, i64>(10)? as u64,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn get_preset_summary(&self, preset_id: &str) -> AppResult<PresetSummary> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT p.id, p.name, p.description, p.mc_version, p.loader, p.accent_color,
                        p.created_at, p.updated_at,
                        COUNT(pm.mod_hash) AS total_mods,
                        COALESCE(SUM(CASE WHEN pm.enabled = 1 THEN 1 ELSE 0 END), 0) AS enabled_mods,
                        COALESCE(SUM(m.file_size), 0) AS total_size
                 FROM presets p
                 LEFT JOIN preset_mods pm ON pm.preset_id = p.id
                 LEFT JOIN mods m ON m.hash = pm.mod_hash
                 WHERE p.id = ?1
                 GROUP BY p.id",
                params![preset_id],
                |r| {
                    Ok(PresetSummary {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        description: r.get(2)?,
                        mc_version: r.get(3)?,
                        loader: r.get(4)?,
                        accent_color: r.get(5)?,
                        created_at: r.get(6)?,
                        updated_at: r.get(7)?,
                        total_mods: r.get::<_, i64>(8)? as usize,
                        enabled_mods: r.get::<_, i64>(9)? as usize,
                        total_size: r.get::<_, i64>(10)? as u64,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("未找到预设: {preset_id}")))
        })
    }

    pub fn get_preset_mods(&self, preset_id: &str) -> AppResult<Vec<PresetModItem>> {
        self.with_conn(|conn| {
            let mut preset_map: HashMap<String, Vec<String>> = HashMap::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT pm.mod_hash, p.name
                     FROM preset_mods pm
                     JOIN presets p ON p.id = pm.preset_id
                     ORDER BY p.name ASC",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (hash, pname) = row?;
                    preset_map.entry(hash).or_default().push(pname);
                }
            }

            let mut stmt = conn.prepare(
                "SELECT pm.preset_id, pm.mod_hash, pm.file_name, pm.enabled, pm.added_at,
                        m.mod_id, m.name, m.version, m.description, m.authors_json, m.loader,
                        m.mc_version, m.license, m.homepage, m.sources, m.file_size,
                        m.default_file_name, m.has_icon, m.dependencies_json, m.imported_at,
                        m.supported_loaders_json
                 FROM preset_mods pm
                 JOIN mods m ON m.hash = pm.mod_hash
                 WHERE pm.preset_id = ?1
                 ORDER BY LOWER(m.name) ASC",
            )?;

            let rows = stmt.query_map(params![preset_id], |r| {
                let hash: String = r.get(1)?;
                let authors_str: String = r.get(9)?;
                let loader_str: String = r.get(10)?;
                let deps_str: String = r.get(18)?;
                let loaders_str: String = r.get(20)?;
                let authors: Vec<String> = serde_json::from_str(&authors_str).unwrap_or_default();
                let dependencies: Vec<ModDependency> =
                    serde_json::from_str(&deps_str).unwrap_or_default();
                let supported_loaders: Vec<ModLoader> =
                    serde_json::from_str(&loaders_str).unwrap_or_default();
                let preset_names = preset_map.get(&hash).cloned().unwrap_or_default();
                Ok(PresetModItem {
                    preset_id: r.get(0)?,
                    mod_hash: hash.clone(),
                    file_name: r.get(2)?,
                    enabled: r.get::<_, i64>(3)? != 0,
                    added_at: r.get(4)?,
                    mod_info: ModInfo {
                        preset_count: preset_names.len(),
                        preset_names,
                        hash,
                        mod_id: r.get(5)?,
                        name: r.get(6)?,
                        version: r.get(7)?,
                        description: r.get(8)?,
                        authors,
                        loader: ModLoader::from_str_lossy(&loader_str),
                        supported_loaders,
                        mc_version: r.get(11)?,
                        license: r.get(12)?,
                        homepage: r.get(13)?,
                        sources: r.get(14)?,
                        file_size: r.get::<_, i64>(15)? as u64,
                        default_file_name: r.get(16)?,
                        has_icon: r.get::<_, i64>(17)? != 0,
                        dependencies,
                        imported_at: r.get(19)?,
                    },
                })
            })?;

            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn add_mod_to_preset(
        &self,
        preset_id: &str,
        mod_hash: &str,
        file_name: &str,
        enabled: bool,
    ) -> AppResult<bool> {
        let now = Utc::now().to_rfc3339();
        let clean_name = strip_disabled_suffix(file_name);
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let changed = tx.execute(
                "INSERT OR IGNORE INTO preset_mods (preset_id, mod_hash, file_name, enabled, added_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    preset_id,
                    mod_hash,
                    clean_name,
                    if enabled { 1i64 } else { 0i64 },
                    now
                ],
            )?;
            if changed > 0 {
                tx.execute(
                    "UPDATE presets SET updated_at = ?1 WHERE id = ?2",
                    params![now, preset_id],
                )?;
            }
            tx.commit()?;
            Ok(changed > 0)
        })
    }

    /// Atomically batch-upsert mods and optionally attach them to a preset inside a single
    /// transaction, eliminating orphan windows between `upsert_mod` and `add_mod_to_preset`.
    /// Returns `(imported_new, reused_existing, added_to_preset)`.
    pub fn import_prepared_mods_batch(
        &self,
        items: &[(&ModInfo, &str, bool, bool)],
        target_preset_id: Option<&str>,
    ) -> AppResult<(usize, usize, usize)> {
        if items.is_empty() {
            return Ok((0, 0, 0));
        }
        let now = Utc::now().to_rfc3339();
        let serialized: Vec<(String, String, String, String)> = items
            .iter()
            .map(|(info, fname, _, _)| {
                let authors_json = serde_json::to_string(&info.authors)?;
                let deps_json = serde_json::to_string(&info.dependencies)?;
                let supported_loaders_json = serde_json::to_string(&info.supported_loaders)?;
                let clean_name = strip_disabled_suffix(fname);
                Ok((authors_json, deps_json, supported_loaders_json, clean_name))
            })
            .collect::<AppResult<Vec<_>>>()?;

        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut imported_new = 0usize;
            let mut reused_existing = 0usize;
            let mut added_to_preset = 0usize;

            {
                let mut check_stmt = tx.prepare("SELECT 1 FROM mods WHERE hash = ?1 LIMIT 1")?;
                let mut upsert_stmt = tx.prepare(
                    "INSERT INTO mods (
                        hash, mod_id, name, version, description, authors_json, loader,
                        mc_version, license, homepage, sources, file_size,
                        default_file_name, has_icon, dependencies_json, supported_loaders_json, imported_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                    ON CONFLICT(hash) DO UPDATE SET
                        mod_id = excluded.mod_id,
                        name = excluded.name,
                        version = excluded.version,
                        description = excluded.description,
                        authors_json = excluded.authors_json,
                        loader = excluded.loader,
                        mc_version = excluded.mc_version,
                        license = excluded.license,
                        homepage = excluded.homepage,
                        sources = excluded.sources,
                        has_icon = MAX(mods.has_icon, excluded.has_icon),
                        dependencies_json = excluded.dependencies_json,
                        supported_loaders_json = excluded.supported_loaders_json",
                )?;
                let mut attach_stmt = tx.prepare(
                    "INSERT OR IGNORE INTO preset_mods (preset_id, mod_hash, file_name, enabled, added_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?;

                for (
                    (info, _fname, enabled, newly_stored),
                    (authors_json, deps_json, supported_loaders_json, clean_name),
                ) in items.iter().zip(serialized.iter())
                {
                    let existed_in_db = check_stmt
                        .query_row(params![info.hash], |_| Ok(()))
                        .optional()?
                        .is_some();

                    upsert_stmt.execute(params![
                        info.hash,
                        info.mod_id,
                        info.name,
                        info.version,
                        info.description,
                        authors_json,
                        info.loader.as_str(),
                        info.mc_version,
                        info.license,
                        info.homepage,
                        info.sources,
                        info.file_size as i64,
                        info.default_file_name,
                        if info.has_icon { 1i64 } else { 0i64 },
                        deps_json,
                        supported_loaders_json,
                        info.imported_at,
                    ])?;

                    if *newly_stored || !existed_in_db {
                        imported_new += 1;
                    } else {
                        reused_existing += 1;
                    }

                    if let Some(pid) = target_preset_id {
                        let changed = attach_stmt.execute(params![
                            pid,
                            info.hash,
                            clean_name,
                            if *enabled { 1i64 } else { 0i64 },
                            now
                        ])?;
                        if changed > 0 {
                            added_to_preset += 1;
                        }
                    }
                }
            }

            if let Some(pid) = target_preset_id {
                if added_to_preset > 0 {
                    tx.execute(
                        "UPDATE presets SET updated_at = ?1 WHERE id = ?2",
                        params![now, pid],
                    )?;
                }
            }

            tx.commit()?;
            Ok((imported_new, reused_existing, added_to_preset))
        })
    }

    pub fn add_library_mods_to_preset_batch(
        &self,
        preset_id: &str,
        mod_hashes: &[String],
    ) -> AppResult<usize> {
        if mod_hashes.is_empty() {
            return Ok(0);
        }
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut added = 0usize;
            {
                let mut lookup =
                    tx.prepare("SELECT default_file_name FROM mods WHERE hash = ?1 LIMIT 1")?;
                let mut insert = tx.prepare(
                    "INSERT OR IGNORE INTO preset_mods (preset_id, mod_hash, file_name, enabled, added_at)
                     VALUES (?1, ?2, ?3, 1, ?4)",
                )?;
                for h in mod_hashes {
                    if let Some(default_name) = lookup
                        .query_row(params![h], |r| r.get::<_, String>(0))
                        .optional()?
                    {
                        let clean_name = strip_disabled_suffix(&default_name);
                        let changed = insert.execute(params![preset_id, h, clean_name, now])?;
                        if changed > 0 {
                            added += 1;
                        }
                    }
                }
            }
            if added > 0 {
                tx.execute(
                    "UPDATE presets SET updated_at = ?1 WHERE id = ?2",
                    params![now, preset_id],
                )?;
            }
            tx.commit()?;
            Ok(added)
        })
    }

    pub fn set_preset_mods_enabled(
        &self,
        preset_id: &str,
        mod_hashes: &[String],
        enabled: bool,
    ) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    "UPDATE preset_mods SET enabled = ?1 WHERE preset_id = ?2 AND mod_hash = ?3",
                )?;
                let flag = if enabled { 1i64 } else { 0i64 };
                for h in mod_hashes {
                    stmt.execute(params![flag, preset_id, h])?;
                }
            }
            tx.execute(
                "UPDATE presets SET updated_at = ?1 WHERE id = ?2",
                params![now, preset_id],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn remove_mods_from_preset(
        &self,
        preset_id: &str,
        mod_hashes: &[String],
    ) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt =
                    tx.prepare("DELETE FROM preset_mods WHERE preset_id = ?1 AND mod_hash = ?2")?;
                for h in mod_hashes {
                    stmt.execute(params![preset_id, h])?;
                }
            }
            tx.execute(
                "UPDATE presets SET updated_at = ?1 WHERE id = ?2",
                params![now, preset_id],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn find_orphan_mod_hashes(&self) -> AppResult<Vec<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT m.hash FROM mods m
                 LEFT JOIN preset_mods pm ON pm.mod_hash = m.hash
                 WHERE pm.mod_hash IS NULL AND NOT EXISTS
                    (SELECT 1 FROM preset_snapshot_mods sm WHERE sm.mod_hash=m.hash)
                    AND NOT EXISTS (SELECT 1 FROM modpack_rollback_files f WHERE f.original_mod=m.hash)",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn delete_mods_by_hashes(&self, hashes: &[String]) -> AppResult<usize> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut removed = 0usize;
            {
                let mut stmt = tx.prepare("DELETE FROM mods WHERE hash = ?1")?;
                for h in hashes {
                    removed += stmt.execute(params![h])?;
                }
            }
            tx.commit()?;
            Ok(removed)
        })
    }

    pub fn delete_mods_by_hashes_returning(&self, hashes: &[String]) -> AppResult<Vec<String>> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut removed = Vec::new();
            {
                let mut stmt = tx.prepare("DELETE FROM mods WHERE hash = ?1 RETURNING hash")?;
                for h in hashes {
                    if let Some(deleted_hash) =
                        stmt.query_row(params![h], |r| r.get::<_, String>(0)).optional()?
                    {
                        removed.push(deleted_hash);
                    }
                }
            }
            tx.commit()?;
            Ok(removed)
        })
    }

    /// Atomically delete all orphan mods (not referenced by any preset) in a single transaction
    /// and return their hashes for subsequent CAS blob cleanup.
    pub fn delete_orphan_mods_atomic(&self) -> AppResult<Vec<String>> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut removed = Vec::new();
            {
                let mut stmt = tx.prepare(
                    "DELETE FROM mods
                     WHERE hash NOT IN (SELECT mod_hash FROM preset_mods)
                     AND hash NOT IN (SELECT mod_hash FROM preset_snapshot_mods)
                     AND hash NOT IN (SELECT original_mod FROM modpack_rollback_files WHERE original_mod IS NOT NULL)
                     RETURNING hash",
                )?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
                for row in rows {
                    removed.push(row?);
                }
            }
            tx.commit()?;
            Ok(removed)
        })
    }

    // ============================================================
    // Account & Microsoft Auth Queries
    // ============================================================

    /// Seed an initial offline account from legacy `settings.launch_player_name` if the
    /// `accounts` table is empty, ensuring seamless backward compatibility.
    pub fn ensure_default_offline_account(&self) -> AppResult<()> {
        let count: i64 = self.with_conn(|conn| {
            let c: i64 = conn.query_row("SELECT COUNT(1) FROM accounts", [], |r| r.get(0))?;
            Ok(c)
        })?;
        if count > 0 {
            return Ok(());
        }
        let legacy_name = self
            .get_setting("launch_player_name")?
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Player".to_string());
        let created = self.create_offline_account(&legacy_name)?;
        self.set_setting("active_account_id", Some(&created.id))?;
        Ok(())
    }

    pub fn get_active_account_id(&self) -> AppResult<Option<String>> {
        self.get_setting("active_account_id")
    }

    pub fn list_account_records(&self) -> AppResult<Vec<AccountRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT * FROM accounts
                 ORDER BY CASE WHEN account_type = 'microsoft' THEN 0 ELSE 1 END,
                          COALESCE(last_used_at, created_at) DESC,
                          created_at ASC",
            )?;
            let rows = stmt.query_map([], account_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn get_account_record(&self, account_id: &str) -> AppResult<Option<AccountRecord>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT * FROM accounts WHERE id = ?1",
                    [account_id],
                    account_from_row,
                )
                .optional()?)
        })
    }

    pub fn upsert_yggdrasil_account(
        &self,
        session: &YggdrasilAuthResult,
        server_name: &str,
        prefetched_meta_b64: Option<&str>,
    ) -> AppResult<AccountRecord> {
        let profile = session
            .selected_profile
            .as_ref()
            .ok_or_else(|| AppError::InvalidInput("请先选择角色".into()))?;
        let client_enc = auth_crypto::encrypt_secret(&session.client_token)?;
        let root = normalize_api_url(&session.api_root)?;
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let record = tx.query_row(
                "INSERT INTO accounts (id, account_type, username, uuid, auth_server_url, auth_server_name,
                    mc_access_token_enc, client_token_enc, prefetched_meta_b64, created_at, updated_at)
                 VALUES (?1, 'yggdrasil', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
                 ON CONFLICT(auth_server_url, uuid COLLATE NOCASE) WHERE account_type = 'yggdrasil'
                 DO UPDATE SET username=excluded.username, auth_server_name=excluded.auth_server_name,
                    mc_access_token_enc=excluded.mc_access_token_enc, client_token_enc=excluded.client_token_enc,
                    prefetched_meta_b64=excluded.prefetched_meta_b64, updated_at=excluded.updated_at
                 RETURNING *",
                params![Uuid::new_v4().to_string(), profile.name, profile.uuid_dashed, root,
                    server_name, session.access_token_enc, client_enc, prefetched_meta_b64, now],
                account_from_row,
            )?;
            tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('active_account_id', ?1)", [&record.id])?;
            tx.commit()?;
            Ok(record)
        })
    }

    pub fn update_yggdrasil_tokens(
        &self,
        previous: &AccountRecord,
        session: &YggdrasilAuthResult,
    ) -> AppResult<AccountRecord> {
        let profile = session
            .selected_profile
            .as_ref()
            .filter(|p| p.uuid_dashed.eq_ignore_ascii_case(&previous.uuid))
            .ok_or_else(|| AppError::Other("服务器未返回原角色，请重新登录外置账号".into()))?;
        let client_enc = auth_crypto::encrypt_secret(&session.client_token)?;
        self.with_conn(|conn| {
            conn.query_row(
                "UPDATE accounts SET username=?1, mc_access_token_enc=?2, client_token_enc=?3, updated_at=?4
                 WHERE id=?5 AND account_type='yggdrasil' AND auth_server_url=?6 AND mc_access_token_enc=?7
                 RETURNING *",
                params![profile.name, session.access_token_enc, client_enc, Utc::now().to_rfc3339(),
                    previous.id, session.api_root, previous.mc_access_token_enc],
                account_from_row,
            ).optional()?.ok_or_else(|| AppError::Other("外置账号已被移除或更新，请重试".into()))
        })
    }

    pub fn get_active_account(&self) -> AppResult<Option<AccountRecord>> {
        if let Some(active_id) = self.get_active_account_id()? {
            if let Some(rec) = self.get_account_record(&active_id)? {
                return Ok(Some(rec));
            }
        }
        let all = self.list_account_records()?;
        if let Some(first) = all.into_iter().next() {
            let _ = self.set_setting("active_account_id", Some(&first.id));
            return Ok(Some(first));
        }
        Ok(None)
    }

    pub fn set_active_account(&self, account_id: &str) -> AppResult<AccountRecord> {
        let rec = self
            .get_account_record(account_id)?
            .ok_or_else(|| AppError::NotFound(format!("未找到账号: {account_id}")))?;
        self.set_setting("active_account_id", Some(&rec.id))?;
        if rec.account_type == "offline" {
            let _ = self.set_setting("launch_player_name", Some(&rec.username));
        }
        Ok(rec)
    }

    pub fn create_offline_account(&self, username: &str) -> AppResult<AccountRecord> {
        let clean = username.trim();
        if clean.is_empty() {
            return Err(AppError::InvalidInput("离线玩家名称不能为空".into()));
        }
        if clean.chars().count() > 32 {
            return Err(AppError::InvalidInput("玩家名称不能超过 32 个字符".into()));
        }
        let id = Uuid::new_v4().to_string();
        let uuid = crate::core::game_launcher::offline_player_uuid(clean);
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO accounts (
                    id, account_type, username, uuid, xuid,
                    ms_refresh_token_enc, mc_access_token_enc, mc_token_expires_at,
                    skin_url, has_avatar, created_at, updated_at, last_used_at
                ) VALUES (?1, 'offline', ?2, ?3, NULL, NULL, NULL, NULL, NULL, 0, ?4, ?4, NULL)",
                params![id, clean, uuid, now],
            )?;
            Ok(())
        })?;
        self.get_account_record(&id)?
            .ok_or_else(|| AppError::Other("创建离线账号后读取失败".into()))
    }

    pub fn update_offline_account(
        &self,
        account_id: &str,
        username: &str,
    ) -> AppResult<AccountRecord> {
        let clean = username.trim();
        if clean.is_empty() {
            return Err(AppError::InvalidInput("离线玩家名称不能为空".into()));
        }
        if clean.chars().count() > 32 {
            return Err(AppError::InvalidInput("玩家名称不能超过 32 个字符".into()));
        }
        let existing = self
            .get_account_record(account_id)?
            .ok_or_else(|| AppError::NotFound(format!("未找到账号: {account_id}")))?;
        if existing.account_type != "offline" {
            return Err(AppError::InvalidInput("仅离线账号支持本地修改名称".into()));
        }
        let uuid = crate::core::game_launcher::offline_player_uuid(clean);
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE accounts SET username = ?1, uuid = ?2, updated_at = ?3 WHERE id = ?4",
                params![clean, uuid, now, account_id],
            )?;
            Ok(())
        })?;
        if self.get_active_account_id()?.as_deref() == Some(account_id) {
            let _ = self.set_setting("launch_player_name", Some(clean));
        }
        self.get_account_record(account_id)?
            .ok_or_else(|| AppError::Other("更新离线账号后读取失败".into()))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_microsoft_account(
        &self,
        username: &str,
        uuid: &str,
        xuid: Option<&str>,
        ms_refresh_token_enc: &str,
        mc_access_token_enc: &str,
        mc_token_expires_at: &str,
        skin_url: Option<&str>,
        has_avatar: bool,
        set_active: bool,
    ) -> AppResult<AccountRecord> {
        let now = Utc::now().to_rfc3339();
        let new_id = Uuid::new_v4().to_string();
        let final_id = self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let existing_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM accounts WHERE account_type = 'microsoft' AND LOWER(uuid) = LOWER(?1) LIMIT 1",
                    params![uuid],
                    |r| r.get(0),
                )
                .optional()?;

            let id = if let Some(eid) = existing_id {
                tx.execute(
                    "UPDATE accounts
                     SET username = ?1,
                         uuid = ?2,
                         xuid = ?3,
                         ms_refresh_token_enc = ?4,
                         mc_access_token_enc = ?5,
                         mc_token_expires_at = ?6,
                         skin_url = ?7,
                         has_avatar = CASE WHEN ?8 = 1 THEN 1 ELSE has_avatar END,
                         updated_at = ?9
                     WHERE id = ?10",
                    params![
                        username,
                        uuid,
                        xuid,
                        ms_refresh_token_enc,
                        mc_access_token_enc,
                        mc_token_expires_at,
                        skin_url,
                        if has_avatar { 1i64 } else { 0i64 },
                        now,
                        eid,
                    ],
                )?;
                eid
            } else {
                tx.execute(
                    "INSERT INTO accounts (
                        id, account_type, username, uuid, xuid,
                        ms_refresh_token_enc, mc_access_token_enc, mc_token_expires_at,
                        skin_url, has_avatar, created_at, updated_at, last_used_at
                    ) VALUES (?1, 'microsoft', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?10)",
                    params![
                        new_id,
                        username,
                        uuid,
                        xuid,
                        ms_refresh_token_enc,
                        mc_access_token_enc,
                        mc_token_expires_at,
                        skin_url,
                        if has_avatar { 1i64 } else { 0i64 },
                        now,
                    ],
                )?;
                new_id
            };
            tx.commit()?;
            Ok(id)
        })?;
        if set_active {
            self.set_setting("active_account_id", Some(&final_id))?;
        }
        self.get_account_record(&final_id)?
            .ok_or_else(|| AppError::Other("保存微软账号后读取失败".into()))
    }

    pub fn delete_account(&self, account_id: &str) -> AppResult<Option<AccountRecord>> {
        let deleted = self.get_account_record(account_id)?;
        let Some(rec) = deleted else {
            return Err(AppError::NotFound(format!("未找到账号: {account_id}")));
        };
        let was_active = self.get_active_account_id()?.as_deref() == Some(account_id);
        self.with_conn(|conn| {
            conn.execute("DELETE FROM accounts WHERE id = ?1", params![account_id])?;
            Ok(())
        })?;
        if was_active {
            let remaining = self.list_account_records()?;
            if let Some(next) = remaining.first() {
                self.set_setting("active_account_id", Some(&next.id))?;
                if next.account_type == "offline" {
                    let _ = self.set_setting("launch_player_name", Some(&next.username));
                }
            } else {
                self.set_setting("active_account_id", None)?;
            }
        }
        Ok(Some(rec))
    }

    pub fn touch_account_last_used(&self, account_id: &str) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE accounts SET last_used_at = ?1 WHERE id = ?2",
                params![now, account_id],
            )?;
            Ok(())
        })
    }

    pub fn get_ms_auth_client_id(&self) -> AppResult<Option<String>> {
        Ok(self
            .get_setting("ms_auth_client_id")?
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()))
    }

    pub fn set_ms_auth_client_id(&self, client_id: Option<&str>) -> AppResult<()> {
        self.set_setting("ms_auth_client_id", client_id)
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledModpack {
    pub id: String,
    pub preset_id: Option<String>,
    pub version_dir: Option<String>,
    pub pack_name: String,
    pub pack_version: String,
    pub format: String,
    pub source: Option<String>,
    pub project_id: Option<String>,
    pub source_version_id: Option<String>,
    pub mc_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub mod_baseline_json: String,
    pub override_baseline_json: String,
    pub installed_at: String,
    pub updated_at: String,
}

const PACK_COLUMNS: &str = "id, preset_id, version_dir, pack_name, pack_version, format, source,
    project_id, source_version_id, mc_version, loader, loader_version, mod_baseline_json,
    override_baseline_json, installed_at, updated_at";

fn read_pack(row: &rusqlite::Row<'_>) -> rusqlite::Result<InstalledModpack> {
    Ok(InstalledModpack {
        id: row.get(0)?,
        preset_id: row.get(1)?,
        version_dir: row.get(2)?,
        pack_name: row.get(3)?,
        pack_version: row.get(4)?,
        format: row.get(5)?,
        source: row.get(6)?,
        project_id: row.get(7)?,
        source_version_id: row.get(8)?,
        mc_version: row.get(9)?,
        loader: row.get(10)?,
        loader_version: row.get(11)?,
        mod_baseline_json: row.get(12)?,
        override_baseline_json: row.get(13)?,
        installed_at: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

pub(crate) fn write_pack(conn: &rusqlite::Connection, p: &InstalledModpack) -> AppResult<()> {
    conn.execute(
        &format!(
            "INSERT INTO installed_modpacks ({PACK_COLUMNS})
            VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
            ON CONFLICT(id) DO UPDATE SET
            preset_id=excluded.preset_id,
            version_dir=excluded.version_dir,
            pack_name=excluded.pack_name,
            pack_version=excluded.pack_version,
            format=excluded.format,
            source=excluded.source,
            project_id=excluded.project_id,
            source_version_id=excluded.source_version_id,
            mc_version=excluded.mc_version,
            loader=excluded.loader,
            loader_version=excluded.loader_version,
            mod_baseline_json=excluded.mod_baseline_json,
            override_baseline_json=excluded.override_baseline_json,
            updated_at=excluded.updated_at"
        ),
        params![
            p.id,
            p.preset_id,
            p.version_dir,
            p.pack_name,
            p.pack_version,
            p.format,
            p.source,
            p.project_id,
            p.source_version_id,
            p.mc_version,
            p.loader,
            p.loader_version,
            p.mod_baseline_json,
            p.override_baseline_json,
            p.installed_at,
            p.updated_at
        ],
    )?;
    Ok(())
}

impl Database {
    pub fn upsert_installed_modpack(&self, pack: &InstalledModpack) -> AppResult<()> {
        self.with_conn(|c| write_pack(c, pack))
    }

    fn find_installed_modpack(
        &self,
        column: &str,
        value: &str,
    ) -> AppResult<Option<InstalledModpack>> {
        self.with_conn(|c| {
            Ok(c.query_row(
                &format!("SELECT {PACK_COLUMNS} FROM installed_modpacks WHERE {column}=?1"),
                [value],
                read_pack,
            )
            .optional()?)
        })
    }

    pub fn get_installed_modpack(&self, id: &str) -> AppResult<InstalledModpack> {
        self.find_installed_modpack("id", id)?
            .ok_or_else(|| AppError::NotFound("找不到整合包安装记录".into()))
    }

    pub fn get_installed_modpack_by_preset(&self, id: &str) -> AppResult<Option<InstalledModpack>> {
        self.find_installed_modpack("preset_id", id)
    }

    pub fn get_installed_modpack_by_version_dir(
        &self,
        dir: &str,
    ) -> AppResult<Option<InstalledModpack>> {
        self.find_installed_modpack("version_dir", dir)
    }

    pub fn list_installed_modpacks(&self) -> AppResult<Vec<InstalledModpack>> {
        self.with_conn(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT {PACK_COLUMNS} FROM installed_modpacks ORDER BY updated_at DESC, id"
            ))?;
            let rows = stmt.query_map([], read_pack)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn delete_installed_modpack(&self, id: &str) -> AppResult<()> {
        self.with_conn(|c| {
            c.execute("DELETE FROM installed_modpacks WHERE id=?1", [id])?;
            Ok(())
        })
    }
}
