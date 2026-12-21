use crate::db::Database;
use crate::error::{AppError, AppResult};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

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

impl Database {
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
            let mut stmt = conn.prepare("SELECT path FROM custom_javas ORDER BY added_at ASC")?;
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
}
