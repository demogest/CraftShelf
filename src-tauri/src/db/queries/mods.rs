use crate::core::modpack::hash::FileHashes;
use crate::db::Database;
use crate::error::AppResult;
use crate::models::{ModDependency, ModInfo, ModLoader};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;

impl Database {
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
                let rows =
                    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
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
                    if let Some(deleted_hash) = stmt
                        .query_row(params![h], |r| r.get::<_, String>(0))
                        .optional()?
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
}
