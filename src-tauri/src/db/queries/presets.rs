use crate::core::storage::{normalize_dir_key, paths_equal};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{CreatePresetInput, PresetSummary, UpdatePresetInput};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

fn normalize_opt_dir(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn set_target(tx: &Transaction<'_>, preset_id: &str, raw: Option<&str>) -> AppResult<()> {
    let target = normalize_opt_dir(raw);
    let key = target.as_deref().map(|d| normalize_dir_key(Path::new(d)));
    let affected = tx.execute(
        "UPDATE presets SET target_mods_dir = ?1, updated_at = ?2 WHERE id = ?3",
        params![target, Utc::now().to_rfc3339(), preset_id],
    )?;
    if affected == 0 {
        return Err(AppError::NotFound(format!("未找到预设: {preset_id}")));
    }
    tx.execute(
        "DELETE FROM dir_active_presets WHERE preset_id = ?1 AND (?2 IS NULL OR dir_key <> ?2)",
        params![preset_id, key],
    )?;
    Ok(())
}

fn upsert_active(conn: &Connection, dir: &Path, preset_id: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO dir_active_presets(dir_key, mods_dir, preset_id, updated_at)
         VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP)
         ON CONFLICT(dir_key) DO UPDATE SET mods_dir = excluded.mods_dir,
             preset_id = excluded.preset_id, updated_at = excluded.updated_at",
        params![normalize_dir_key(dir), dir.to_string_lossy(), preset_id],
    )?;
    Ok(())
}

impl Database {
    pub fn create_preset(&self, input: &CreatePresetInput) -> AppResult<PresetSummary> {
        self.create_preset_with_target(input, None)
    }

    pub fn create_preset_with_target(
        &self,
        input: &CreatePresetInput,
        target_mods_dir: Option<&str>,
    ) -> AppResult<PresetSummary> {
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
                "INSERT INTO presets (id, name, description, mc_version, loader, accent_color, created_at, updated_at, target_mods_dir)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    name,
                    input.description.trim(),
                    input.mc_version.trim(),
                    loader,
                    accent,
                    now,
                    now,
                    normalize_opt_dir(target_mods_dir)
                ],
            )?;
            Ok(())
        })?;
        self.get_preset_summary(&id)
    }

    pub fn update_preset(&self, input: &UpdatePresetInput) -> AppResult<PresetSummary> {
        self.update_preset_with_target(input, None)
    }

    pub fn update_preset_with_target(
        &self,
        input: &UpdatePresetInput,
        target_mods_dir: Option<Option<&str>>,
    ) -> AppResult<PresetSummary> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("预设名称不能为空".into()));
        }
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let affected = tx.execute(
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
            if let Some(target) = target_mods_dir {
                set_target(&tx, &input.id, target)?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.get_preset_summary(&input.id)
    }

    pub fn set_preset_target_mods_dir(
        &self,
        preset_id: &str,
        target_mods_dir: Option<&str>,
    ) -> AppResult<PresetSummary> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            set_target(&tx, preset_id, target_mods_dir)?;
            tx.commit()?;
            Ok(())
        })?;
        self.get_preset_summary(preset_id)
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
                "INSERT INTO presets (id, name, description, mc_version, loader, accent_color, created_at, updated_at, target_mods_dir)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    new_id,
                    final_name,
                    source.description,
                    source.mc_version,
                    source.loader,
                    source.accent_color,
                    now,
                    now,
                    source.target_mods_dir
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
            let active = load_active_presets(conn)?;
            let mut stmt = conn.prepare(&format!(
                "{SUMMARY_SELECT} GROUP BY p.id ORDER BY p.created_at ASC"
            ))?;
            let rows = stmt.query_map([], |r| read_summary(r, &active))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn get_preset_summary(&self, preset_id: &str) -> AppResult<PresetSummary> {
        self.with_conn(|conn| {
            let active = load_active_presets(conn)?;
            conn.query_row(
                &format!("{SUMMARY_SELECT} WHERE p.id = ?1 GROUP BY p.id"),
                [preset_id],
                |r| read_summary(r, &active),
            )
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("未找到预设: {preset_id}")))
        })
    }

    pub fn get_active_preset_for_dir(&self, dir: &Path) -> AppResult<Option<String>> {
        let key = normalize_dir_key(dir);
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT preset_id FROM dir_active_presets WHERE dir_key = ?1",
                    [key],
                    |r| r.get(0),
                )
                .optional()?)
        })
    }

    pub fn set_active_preset_for_dir(&self, dir: &Path, preset_id: &str) -> AppResult<()> {
        self.with_conn(|conn| upsert_active(conn, dir, preset_id))
    }

    pub fn is_preset_active_in_dir(&self, preset_id: &str, dir: &Path) -> AppResult<bool> {
        Ok(self.get_active_preset_for_dir(dir)?.as_deref() == Some(preset_id))
    }

    pub fn resolve_preset_mods_dir(&self, preset_id: &str) -> AppResult<Option<PathBuf>> {
        self.with_conn(|conn| {
            let dirs = conn
                .query_row(
                    "SELECT p.target_mods_dir, m.version_dir FROM presets p
                 LEFT JOIN installed_modpacks m ON m.preset_id = p.id WHERE p.id = ?1",
                    [preset_id],
                    |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?,
                            r.get::<_, Option<String>>(1)?,
                        ))
                    },
                )
                .optional()?;
            Ok(dirs.and_then(|(target, version)| {
                normalize_opt_dir(target.as_deref())
                    .map(PathBuf::from)
                    .or_else(|| {
                        normalize_opt_dir(version.as_deref()).map(|v| PathBuf::from(v).join("mods"))
                    })
            }))
        })
    }

    pub fn list_bound_mods_dirs(&self) -> AppResult<Vec<PathBuf>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT target_mods_dir FROM presets WHERE trim(target_mods_dir) <> ''
                 UNION SELECT mods_dir FROM dir_active_presets WHERE trim(mods_dir) <> ''",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut seen = HashSet::new();
            let mut dirs = Vec::new();
            for row in rows {
                let dir = PathBuf::from(row?);
                if seen.insert(normalize_dir_key(&dir)) {
                    dirs.push(dir);
                }
            }
            Ok(dirs)
        })
    }

    /// Keep the journal available for file recovery until all active state is durable.
    pub(crate) fn commit_preset_switch(
        &self,
        dir: &Path,
        preset_id: &str,
        switch_journal_key: &str,
    ) -> AppResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            upsert_active(&tx, dir, preset_id)?;
            tx.execute("DELETE FROM settings WHERE key = ?1", [switch_journal_key])?;
            let configured: Option<String> = tx
                .query_row(
                    "SELECT value FROM settings WHERE key = 'game_mods_dir'",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            if configured
                .as_deref()
                .is_none_or(|d| paths_equal(Path::new(d), dir))
            {
                tx.execute(
                    "INSERT INTO settings(key, value) VALUES ('active_preset_id', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [preset_id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }
}

const SUMMARY_SELECT: &str =
    "SELECT p.id, p.name, p.description, p.mc_version, p.loader, p.accent_color,
            p.created_at, p.updated_at, p.target_mods_dir,
            COUNT(pm.mod_hash) AS total_mods,
            COALESCE(SUM(CASE WHEN pm.enabled = 1 THEN 1 ELSE 0 END), 0) AS enabled_mods,
            COALESCE(SUM(m.file_size), 0) AS total_size
     FROM presets p
     LEFT JOIN preset_mods pm ON pm.preset_id = p.id
     LEFT JOIN mods m ON m.hash = pm.mod_hash";

fn load_active_presets(conn: &Connection) -> rusqlite::Result<HashMap<String, String>> {
    let mut stmt = conn.prepare("SELECT dir_key, preset_id FROM dir_active_presets")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

fn read_summary(
    r: &rusqlite::Row<'_>,
    active: &HashMap<String, String>,
) -> rusqlite::Result<PresetSummary> {
    let id: String = r.get(0)?;
    let target_mods_dir: Option<String> = r.get(8)?;
    let is_active_in_dir = target_mods_dir
        .as_deref()
        .is_some_and(|dir| active.get(&normalize_dir_key(Path::new(dir))) == Some(&id));
    Ok(PresetSummary {
        id,
        name: r.get(1)?,
        description: r.get(2)?,
        mc_version: r.get(3)?,
        loader: r.get(4)?,
        accent_color: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
        target_mods_dir,
        is_active_in_dir,
        total_mods: r.get::<_, i64>(9)? as usize,
        enabled_mods: r.get::<_, i64>(10)? as usize,
        total_size: r.get::<_, i64>(11)? as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CreatePresetCommandInput, UpdatePresetCommandInput};
    use serde_json::json;

    fn input(name: &str) -> CreatePresetInput {
        CreatePresetInput {
            name: name.into(),
            description: String::new(),
            mc_version: String::new(),
            loader: "fabric".into(),
            accent_color: String::new(),
        }
    }

    #[test]
    fn command_inputs_distinguish_missing_null_blank_and_trimmed_paths() {
        let mut value = serde_json::to_value(input("A")).unwrap();
        let create: CreatePresetCommandInput = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(create.base.name, "A");
        assert_eq!(create.target_mods_dir, None);
        value["id"] = json!("a");
        let parse = |v| serde_json::from_value::<UpdatePresetCommandInput>(v).unwrap();
        let omitted = parse(value.clone());
        assert_eq!(omitted.target_mods_dir, None);
        assert!(serde_json::to_value(omitted)
            .unwrap()
            .get("targetModsDir")
            .is_none());
        for blank in [json!(null), json!(""), json!("   ")] {
            value["targetModsDir"] = blank;
            assert_eq!(parse(value.clone()).target_mods_dir, Some(None));
        }
        value["targetModsDir"] = json!(r"  E:\Pack A\mods  ");
        assert_eq!(
            parse(value).target_mods_dir,
            Some(Some(r"E:\Pack A\mods".into()))
        );
    }

    #[test]
    fn cloned_presets_inherit_bindings_and_directories_activate_independently() -> AppResult<()> {
        let db = Database::open(Path::new(":memory:"))?;
        let a = db.create_preset_with_target(&input("A"), Some("  PackA/mods  "))?;
        assert_eq!(a.target_mods_dir.as_deref(), Some("PackA/mods"));
        assert!(!a.is_active_in_dir);
        db.set_active_preset_for_dir(Path::new("PackA/mods/"), &a.id)?;
        let sibling = db.clone_preset(&a.id, "Sibling")?;
        assert_eq!(sibling.target_mods_dir, a.target_mods_dir);
        assert!(!sibling.is_active_in_dir);
        let b = db.create_preset_with_target(&input("B"), Some("PackB/mods"))?;
        db.set_active_preset_for_dir(Path::new("PackB/mods"), &b.id)?;
        assert!(db.get_preset_summary(&a.id)?.is_active_in_dir);
        assert!(db.get_preset_summary(&b.id)?.is_active_in_dir);
        let active: HashSet<_> = db
            .list_presets()?
            .into_iter()
            .filter(|p| p.is_active_in_dir)
            .map(|p| p.id)
            .collect();
        assert_eq!(active, HashSet::from([a.id, b.id]));
        assert_eq!(db.list_bound_mods_dirs()?.len(), 2);
        Ok(())
    }

    #[test]
    fn target_changes_remove_only_stale_active_rows() -> AppResult<()> {
        let db = Database::open(Path::new(":memory:"))?;
        let preset = db.create_preset(&input("A"))?;
        let id = &preset.id;
        let a = Path::new("PackA/mods");
        let b = Path::new("PackB/mods");
        db.set_active_preset_for_dir(a, id)?;
        db.set_active_preset_for_dir(b, id)?;
        let bound = db.set_preset_target_mods_dir(id, Some(" PackB/mods/ "))?;
        assert!(bound.is_active_in_dir);
        assert_eq!(db.get_active_preset_for_dir(a)?, None);
        let update = UpdatePresetInput {
            id: id.clone(),
            name: "Renamed".into(),
            description: preset.description,
            mc_version: preset.mc_version,
            loader: preset.loader,
            accent_color: preset.accent_color,
        };
        assert!(db.update_preset(&update)?.is_active_in_dir);
        let moved = db.update_preset_with_target(&update, Some(Some("PackA/mods")))?;
        assert!(!moved.is_active_in_dir);
        assert_eq!(db.get_active_preset_for_dir(b)?, None);
        assert_eq!(db.resolve_preset_mods_dir(id)?, Some(a.to_owned()));
        db.set_active_preset_for_dir(a, id)?;
        let cleared = db.update_preset_with_target(&update, Some(None))?;
        assert_eq!(cleared.target_mods_dir, None);
        assert_eq!(db.get_active_preset_for_dir(a)?, None);
        assert!(db.list_bound_mods_dirs()?.is_empty());
        Ok(())
    }

    #[test]
    fn explicit_target_takes_precedence_over_installed_version() -> AppResult<()> {
        let db = Database::open(Path::new(":memory:"))?;
        let p = db.create_preset_with_target(&input("Pack"), Some("  "))?;
        assert_eq!(db.resolve_preset_mods_dir(&p.id)?, None);
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO installed_modpacks(id, preset_id, version_dir, pack_name, pack_version,
                     format, mod_baseline_json, override_baseline_json, installed_at, updated_at)
                 VALUES ('pack', ?1, 'Pack', 'Pack', '1', 'mrpack', '[]', '{}', 'then', 'now')",
                [&p.id],
            )?;
            Ok(())
        })?;
        assert_eq!(
            db.resolve_preset_mods_dir(&p.id)?,
            Some(Path::new("Pack").join("mods"))
        );
        db.set_preset_target_mods_dir(&p.id, Some("custom"))?;
        assert_eq!(
            db.resolve_preset_mods_dir(&p.id)?,
            Some(PathBuf::from("custom"))
        );
        Ok(())
    }
}
