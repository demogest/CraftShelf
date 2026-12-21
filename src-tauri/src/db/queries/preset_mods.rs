use crate::db::Database;
use crate::error::AppResult;
use crate::models::{ModDependency, ModInfo, ModLoader, PresetModItem};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;

fn strip_disabled_suffix(file_name: &str) -> String {
    if file_name.len() >= 9 {
        let split = file_name.len() - 9;
        if file_name.is_char_boundary(split) && file_name[split..].eq_ignore_ascii_case(".disabled")
        {
            return file_name[..split].to_string();
        }
    }
    file_name.to_string()
}

impl Database {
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
                let rows =
                    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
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

    pub fn remove_mods_from_preset(&self, preset_id: &str, mod_hashes: &[String]) -> AppResult<()> {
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
}
