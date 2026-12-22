use super::{storage::CasStorage, sync_engine};
use crate::{
    db::Database,
    error::{AppError, AppResult},
    models::AppConfig,
};
use chrono::Utc;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: String,
    pub label: String,
    pub reason: String,
    pub mc_version: String,
    pub loader: String,
    pub created_at: String,
    pub mod_count: i64,
}

#[derive(Serialize, Default)]
pub struct SnapshotDiff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    pub toggled: Vec<String>,
}

pub fn create_preset_snapshot(
    db: &Database,
    pid: &str,
    label: &str,
    reason: &str,
) -> AppResult<String> {
    let id = uuid::Uuid::new_v4().to_string();
    db.with_conn(|conn| {
        let tx = conn.transaction()?;
        if tx.execute(
            "INSERT INTO preset_snapshots(id,preset_id,label,reason,mc_version,loader,created_at)
             SELECT ?1,id,?2,?3,mc_version,loader,?4 FROM presets WHERE id=?5",
            params![id, label, reason, Utc::now().to_rfc3339(), pid],
        )? != 1
        {
            return Err(AppError::NotFound("预设不存在".into()));
        }
        tx.execute(
            "INSERT INTO preset_snapshot_mods(snapshot_id,mod_hash,file_name,enabled)
             SELECT ?1,mod_hash,file_name,enabled FROM preset_mods WHERE preset_id=?2",
            params![id, pid],
        )?;
        tx.commit()?;
        Ok(id)
    })
}

pub fn list_preset_snapshots(db: &Database, pid: &str) -> AppResult<Vec<Snapshot>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT s.id,label,reason,mc_version,loader,created_at,
             (SELECT count(*) FROM preset_snapshot_mods WHERE snapshot_id=s.id)
             FROM preset_snapshots s WHERE preset_id=?1 ORDER BY created_at DESC,rowid DESC",
        )?;
        let rows = stmt.query_map([pid], |r| {
            Ok(Snapshot {
                id: r.get(0)?,
                label: r.get(1)?,
                reason: r.get(2)?,
                mc_version: r.get(3)?,
                loader: r.get(4)?,
                created_at: r.get(5)?,
                mod_count: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    })
}

fn require_snapshot(c: &Connection, pid: &str, id: &str) -> AppResult<()> {
    if !c.query_row(
        "SELECT EXISTS(SELECT 1 FROM preset_snapshots WHERE id=?1 AND preset_id=?2)",
        [id, pid],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(AppError::NotFound("该预设中没有此快照".into()));
    }
    Ok(())
}

struct Entry {
    hash: String,
    mod_id: String,
    name: String,
    version: String,
    file: String,
    enabled: bool,
}

// Changes are in restore direction. Match exact blobs before pairing different builds
// of the same mod, including presets containing multiple versions of one mod ID.
pub fn diff_preset_snapshot(db: &Database, pid: &str, id: &str) -> AppResult<SnapshotDiff> {
    db.with_conn(|c| {
        require_snapshot(c, pid, id)?;
        let mut stmt = c.prepare(
            "SELECT hash,mod_id,name,version,file_name,enabled,target FROM mods JOIN (
             SELECT mod_hash,file_name,enabled,0 AS target FROM preset_mods WHERE preset_id=?1
             UNION ALL SELECT mod_hash,file_name,enabled,1 FROM preset_snapshot_mods WHERE snapshot_id=?2
             ) ON hash=mod_hash ORDER BY name,hash",
        )?;
        let mut current = Vec::new();
        let mut target = Vec::new();
        let mut rows = stmt.query([pid, id])?;
        while let Some(r) = rows.next()? {
            let list = if r.get::<_, bool>(6)? {
                &mut target
            } else {
                &mut current
            };
            list.push(Entry {
                hash: r.get(0)?,
                mod_id: r.get(1)?,
                name: r.get(2)?,
                version: r.get(3)?,
                file: r.get(4)?,
                enabled: r.get(5)?,
            });
        }
        let mut diff = SnapshotDiff::default();
        for exact in [true, false] {
            target.retain(|t| {
                let Some(i) = current.iter().position(|a| {
                    if exact {
                        a.hash == t.hash
                    } else {
                        !t.mod_id.is_empty() && a.mod_id == t.mod_id
                    }
                }) else {
                    return true;
                };
                let a = current.remove(i);
                if !exact || a.file != t.file {
                    diff.changed.push(format!(
                        "{} · {} ({}) → {} ({})",
                        t.name, a.version, a.file, t.version, t.file
                    ));
                }
                if a.enabled != t.enabled {
                    diff.toggled.push(format!(
                        "{} → {}",
                        t.name,
                        if t.enabled { "启用" } else { "禁用" }
                    ));
                }
                false
            });
        }
        diff.added = target.into_iter().map(|t| t.file).collect();
        diff.removed = current.into_iter().map(|a| a.file).collect();
        Ok(diff)
    })
}

pub fn restore_preset_snapshot(
    db: &Database,
    storage: &CasStorage,
    pid: &str,
    id: &str,
    auto_sync_game_mods_dir: Option<&Path>,
    disabled_mode: &str,
) -> AppResult<bool> {
    let _guard = storage.begin_write()?;
    let hashes = db.with_conn(|c| {
        require_snapshot(c, pid, id)?;
        let mut stmt =
            c.prepare("SELECT mod_hash FROM preset_snapshot_mods WHERE snapshot_id=?1")?;
        let rows = stmt.query_map([id], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })?;
    for hash in hashes {
        storage.verify_blob(&hash)?;
    }
    let mut journal = super::modpack::upgrade::Journal::default();
    let deployed = db.with_conn(|c| {
        let tx = c.transaction()?;
        require_snapshot(&tx, pid, id)?;
        let deployed = super::modpack::upgrade::restore_files(&tx, storage, id, &mut journal)?;
        let now = Utc::now().to_rfc3339();
        tx.execute("DELETE FROM preset_mods WHERE preset_id=?1", [pid])?;
        tx.execute(
            "INSERT INTO preset_mods(preset_id,mod_hash,file_name,enabled,added_at)
             SELECT ?1,mod_hash,file_name,enabled,?2 FROM preset_snapshot_mods WHERE snapshot_id=?3",
            params![pid, now, id],
        )?;
        tx.execute(
            "UPDATE presets SET updated_at=?1 WHERE id=?2",
            params![now, pid],
        )?;
        tx.commit()?;
        Ok(deployed)
    })?;
    journal.commit();
    if deployed {
        // The file journal already restored this version without touching untracked JARs.
        return Ok(true);
    }
    sync_if_active(db, storage, pid, auto_sync_game_mods_dir, disabled_mode)
        .map_err(|e| AppError::Other(format!("预设已恢复，但同步游戏目录失败：{e}")))
}

fn is_active(db: &Database, cfg: &AppConfig, pid: &str, dir: &Path) -> AppResult<bool> {
    Ok(db.is_preset_active_in_dir(pid, dir)?
        || (db.get_active_preset_for_dir(dir)?.is_none()
            && cfg.active_preset_id.as_deref() == Some(pid)
            && cfg
                .game_mods_dir
                .as_deref()
                .map(Path::new)
                .is_some_and(|g| super::storage::paths_equal(g, dir))))
}

// Callers hold the write lock through the running-game check and deployment.
pub(super) fn active_mods_dir(
    db: &Database,
    cfg: &AppConfig,
    pid: &str,
) -> AppResult<Option<PathBuf>> {
    let target = db.resolve_preset_mods_dir(pid)?.or_else(|| {
        cfg.game_mods_dir
            .as_deref()
            .filter(|_| cfg.active_preset_id.as_deref() == Some(pid))
            .map(PathBuf::from)
    });
    match target {
        Some(dir) if is_active(db, cfg, pid, &dir)? => Ok(Some(dir)),
        _ => Ok(None),
    }
}

// Caller holds begin_write. Recheck the binding under the lock after remote work.
pub(super) fn sync_if_active(
    db: &Database,
    storage: &CasStorage,
    pid: &str,
    dir: Option<&Path>,
    mode: &str,
) -> AppResult<bool> {
    let Some(dir) = dir else { return Ok(false) };
    let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
    if cfg.disabled_mode != mode || !is_active(db, &cfg, pid, dir)? {
        return Ok(false);
    }
    sync_engine::apply_preset_locked(db, storage, pid, dir, mode)?;
    Ok(true)
}

pub fn delete_expired_snapshots(db: &Database, pid: &str, before: &str) -> AppResult<usize> {
    let cutoff = chrono::DateTime::parse_from_rfc3339(before)
        .map_err(|_| AppError::InvalidInput("清理日期无效".into()))?;
    if cutoff > Utc::now() {
        return Err(AppError::InvalidInput("清理日期不能晚于今天".into()));
    }
    db.with_conn(|c| {
        Ok(c.execute(
        "DELETE FROM preset_snapshots WHERE preset_id=?1 AND julianday(created_at)<julianday(?2)",
        [pid,before],
    )?)
    })
}

pub fn delete_preset_snapshot(db: &Database, id: &str) -> AppResult<()> {
    db.with_conn(|c| {
        if c.execute("DELETE FROM preset_snapshots WHERE id=?1", [id])? == 0 {
            return Err(AppError::NotFound("快照不存在".into()));
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CreatePresetInput;

    #[test]
    fn directory_activity_takes_priority_over_legacy_settings() -> AppResult<()> {
        let tmp = tempfile::tempdir()?;
        let cas = CasStorage::new(tmp.path())?;
        let db = Database::open(&cas.db_path())?;
        let dir = tmp.path().join("version/mods");
        let p = db.create_preset_with_target(
            &CreatePresetInput {
                name: "active".into(),
                description: String::new(),
                mc_version: String::new(),
                loader: "fabric".into(),
                accent_color: String::new(),
            },
            dir.to_str(),
        )?;
        let other = db.clone_preset(&p.id, "other")?;
        db.set_setting("game_mods_dir", dir.to_str())?;
        db.set_setting("active_preset_id", Some(&other.id))?;
        db.set_active_preset_for_dir(&dir, &p.id)?;
        let _guard = cas.begin_write()?;
        let cfg = db.get_config(&cas.data_dir().to_string_lossy())?;
        assert_eq!(active_mods_dir(&db, &cfg, &other.id)?, None);
        assert!(!sync_if_active(
            &db,
            &cas,
            &other.id,
            Some(&dir),
            &cfg.disabled_mode
        )?);
        assert!(!sync_if_active(&db, &cas, &p.id, Some(&dir), "stale")?);
        assert!(!dir.exists());
        assert!(sync_if_active(
            &db,
            &cas,
            &p.id,
            Some(&dir),
            &cfg.disabled_mode
        )?);
        assert!(dir.is_dir());
        Ok(())
    }

    #[test]
    fn expiry_only_deletes_older_snapshots_of_this_preset() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&tmp.path().join("db")).unwrap();
        let p = db
            .create_preset(&CreatePresetInput {
                name: "p".into(),
                description: String::new(),
                mc_version: String::new(),
                loader: "fabric".into(),
                accent_color: String::new(),
            })
            .unwrap();
        let other = db.clone_preset(&p.id, "second").unwrap();
        create_preset_snapshot(&db, &p.id, "expired", "manual").unwrap();
        create_preset_snapshot(&db, &other.id, "other", "manual").unwrap();
        db.with_conn(|c| {
            c.execute(
                "UPDATE preset_snapshots SET created_at='2000-01-01T00:00:00Z'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let keep = create_preset_snapshot(&db, &p.id, "keep", "manual").unwrap();
        assert_eq!(
            delete_expired_snapshots(&db, &p.id, "2001-01-01T00:00:00Z").unwrap(),
            1
        );
        assert_eq!(list_preset_snapshots(&db, &p.id).unwrap()[0].id, keep);
        assert_eq!(list_preset_snapshots(&db, &other.id).unwrap().len(), 1);
    }

    #[test]
    fn snapshot_protects_disabled_blob_and_restores_only_its_own_preset() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = db
            .create_preset(&CreatePresetInput {
                name: "test".into(),
                description: String::new(),
                mc_version: "1.21".into(),
                loader: "fabric".into(),
                accent_color: String::new(),
            })
            .unwrap()
            .id;
        let path = tmp.path().join("a.jar.disabled");
        std::fs::write(&path, b"original").unwrap();
        sync_engine::import_jar_paths(&db, &cas, &[path], Some(&p), |_| {}).unwrap();
        let old = db.get_preset_mods(&p).unwrap().remove(0);
        let id = create_preset_snapshot(&db, &p, "before", "manual").unwrap();
        let game = tmp.path().join("game/mods");
        db.set_setting("game_mods_dir", game.to_str()).unwrap();
        db.set_setting("active_preset_id", Some(&p)).unwrap();
        assert_eq!(list_preset_snapshots(&db, &p).unwrap()[0].mod_count, 1);
        db.set_preset_mods_enabled(&p, std::slice::from_ref(&old.mod_hash), true)
            .unwrap();
        assert_eq!(diff_preset_snapshot(&db, &p, &id).unwrap().toggled.len(), 1);
        db.remove_mods_from_preset(&p, std::slice::from_ref(&old.mod_hash))
            .unwrap();
        assert_eq!(diff_preset_snapshot(&db, &p, &id).unwrap().added.len(), 1);
        assert!(db.find_orphan_mod_hashes().unwrap().is_empty());
        assert!(db.delete_orphan_mods_atomic().unwrap().is_empty());
        assert!(restore_preset_snapshot(&db, &cas, "wrong", &id, None, "suffix").is_err());
        assert!(restore_preset_snapshot(&db, &cas, &p, &id, Some(&game), "omit").unwrap());
        assert!(game.is_dir());
        assert!(!game.join(&old.file_name).exists());
        let item = db.get_preset_mods(&p).unwrap().remove(0);
        assert!(!item.enabled);
        assert_eq!(item.file_name, old.file_name);
        let mut info = old.mod_info.clone();
        info.hash = cas.store_blob_from_bytes(b"new").unwrap().0;
        info.version = "2".into();
        db.upsert_mod(&info).unwrap();
        db.with_conn(|c| {
            c.execute("UPDATE preset_mods SET mod_hash=?1", [&info.hash])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(diff_preset_snapshot(&db, &p, &id).unwrap().changed.len(), 1);
        std::fs::write(cas.verify_blob(&old.mod_hash).unwrap(), b"corrupt").unwrap();
        assert!(restore_preset_snapshot(&db, &cas, &p, &id, None, "suffix").is_err());
        assert_eq!(db.get_preset_mods(&p).unwrap()[0].mod_hash, info.hash);
        delete_preset_snapshot(&db, &id).unwrap();
        assert_eq!(db.delete_orphan_mods_atomic().unwrap(), [old.mod_hash]);
    }
}
