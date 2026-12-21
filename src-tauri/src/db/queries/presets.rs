use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{CreatePresetInput, PresetSummary, UpdatePresetInput};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

impl Database {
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
}
