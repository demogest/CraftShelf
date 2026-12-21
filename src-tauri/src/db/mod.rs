pub mod migrations;
pub mod queries;

use crate::error::AppResult;
use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

pub struct Database {
    conn: Mutex<Connection>,
}

#[cfg(test)]
#[test]
fn yggdrasil_migration_preserves_legacy_accounts_and_is_idempotent() -> AppResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.db");
    Connection::open(&path)?.execute_batch(
        "CREATE TABLE accounts (
            id TEXT PRIMARY KEY, account_type TEXT NOT NULL, username TEXT NOT NULL,
            uuid TEXT NOT NULL, xuid TEXT, ms_refresh_token_enc TEXT, mc_access_token_enc TEXT,
            mc_token_expires_at TEXT, skin_url TEXT, has_avatar INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL, updated_at TEXT NOT NULL, last_used_at TEXT
         );
         INSERT INTO accounts (id, account_type, username, uuid, created_at, updated_at)
         VALUES ('old', 'offline', 'Steve', 'uuid', 'then', 'then');",
    )?;
    for _ in 0..2 {
        let db = Database::open(&path)?;
        db.with_conn(|conn| {
            let name: String = conn.query_row(
                "SELECT username FROM accounts WHERE id='old' AND auth_server_url IS NULL
                 AND auth_server_name IS NULL AND client_token_enc IS NULL AND prefetched_meta_b64 IS NULL",
                [], |r| r.get(0),
            )?;
            assert_eq!(name, "Steve");
            Ok(())
        })?;
    }
    Ok(())
}

impl Database {
    pub fn open(path: &Path) -> AppResult<Self> {
        let mut conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON;")?;
        // Changing journal mode persists on disk. Refuse newer schemas first.
        migrations::migrate(&mut conn)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            ",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn checkpoint_wal(&self) -> AppResult<()> {
        self.with_conn(|conn| {
            let (busy, _log, _checkpointed): (i64, i64, i64) =
                conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
            if busy != 0 {
                return Err(crate::error::AppError::Other(
                    "数据库当前正忙，无法完成 WAL 检查点同步，请稍后重试".into(),
                ));
            }
            Ok(())
        })
    }

    /// Create an atomic, consistent snapshot of the SQLite database at `dest` while holding
    /// the database connection lock (uses SQLite `VACUUM INTO` to a unique temp file + swap).
    pub fn backup_to_file(&self, dest: &Path) -> AppResult<()> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp_name = format!(
            "{}.{}.bak.tmp",
            dest.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("craftshelf.db"),
            uuid::Uuid::new_v4()
        );
        let tmp_path = dest
            .parent()
            .map(|p| p.join(&tmp_name))
            .unwrap_or_else(|| std::path::PathBuf::from(&tmp_name));
        let tmp_str = tmp_path.to_str().ok_or_else(|| {
            crate::error::AppError::InvalidInput("目标数据库路径包含无效 UTF-8 字符".into())
        })?;

        let _ = std::fs::remove_file(&tmp_path);

        let res = self.with_conn(|conn| {
            conn.execute("VACUUM INTO ?1", rusqlite::params![tmp_str])?;
            Ok(())
        });

        if let Err(e) = res {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }

        // Remove stale WAL/SHM sidecars in destination directory before swapping in the fresh DB
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = dest.as_os_str().to_os_string();
            sidecar.push(suffix);
            let _ = std::fs::remove_file(std::path::PathBuf::from(sidecar));
        }

        if dest.symlink_metadata().is_ok() {
            let backup_old = tmp_path.with_extension("old");
            let _ = std::fs::remove_file(&backup_old);
            if std::fs::rename(dest, &backup_old).is_ok() {
                match std::fs::rename(&tmp_path, dest) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(&backup_old);
                    }
                    Err(e) => {
                        let _ = std::fs::rename(&backup_old, dest);
                        let _ = std::fs::remove_file(&tmp_path);
                        return Err(e.into());
                    }
                }
            } else {
                std::fs::remove_file(dest)?;
                if let Err(e) = std::fs::rename(&tmp_path, dest) {
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(e.into());
                }
            }
        } else if let Err(e) = std::fs::rename(&tmp_path, dest) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e.into());
        }

        Ok(())
    }

    pub fn with_conn<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T>,
    {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| crate::error::AppError::Other("数据库锁异常".into()))?;
        f(&mut guard)
    }
}
