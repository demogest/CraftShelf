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
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;
            ",
        )?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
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

    fn migrate(&self) -> AppResult<()> {
        self.with_conn(|conn| {
            conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS mods (
                    hash TEXT PRIMARY KEY,
                    mod_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    version TEXT NOT NULL,
                    description TEXT NOT NULL,
                    authors_json TEXT NOT NULL,
                    loader TEXT NOT NULL,
                    mc_version TEXT,
                    license TEXT,
                    homepage TEXT,
                    sources TEXT,
                    file_size INTEGER NOT NULL,
                    default_file_name TEXT NOT NULL,
                    has_icon INTEGER NOT NULL DEFAULT 0,
                    dependencies_json TEXT NOT NULL,
                    supported_loaders_json TEXT NOT NULL DEFAULT '[]',
                    imported_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS presets (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    description TEXT NOT NULL DEFAULT '',
                    mc_version TEXT NOT NULL DEFAULT '',
                    loader TEXT NOT NULL DEFAULT 'fabric',
                    accent_color TEXT NOT NULL DEFAULT '#10B981',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS installed_modpacks (
                    id TEXT PRIMARY KEY,
                    preset_id TEXT UNIQUE REFERENCES presets(id) ON DELETE SET NULL,
                    version_dir TEXT UNIQUE,
                    pack_name TEXT NOT NULL,
                    pack_version TEXT NOT NULL,
                    format TEXT NOT NULL,
                    source TEXT CHECK(source IN ('modrinth','curseforge','local')),
                    project_id TEXT,
                    source_version_id TEXT,
                    mc_version TEXT,
                    loader TEXT,
                    loader_version TEXT,
                    mod_baseline_json TEXT NOT NULL,
                    override_baseline_json TEXT NOT NULL,
                    installed_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TRIGGER IF NOT EXISTS remove_orphan_pack AFTER DELETE ON presets
                BEGIN
                    DELETE FROM installed_modpacks WHERE preset_id IS NULL AND version_dir IS NULL;
                END;

                CREATE TABLE IF NOT EXISTS preset_mods (
                    preset_id TEXT NOT NULL,
                    mod_hash TEXT NOT NULL,
                    file_name TEXT NOT NULL,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    added_at TEXT NOT NULL,
                    PRIMARY KEY (preset_id, mod_hash),
                    FOREIGN KEY (preset_id) REFERENCES presets(id) ON DELETE CASCADE,
                    FOREIGN KEY (mod_hash) REFERENCES mods(hash) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_preset_mods_preset ON preset_mods(preset_id);
                CREATE INDEX IF NOT EXISTS idx_preset_mods_hash ON preset_mods(mod_hash);
                CREATE INDEX IF NOT EXISTS idx_mods_mod_id ON mods(mod_id);

                CREATE TABLE IF NOT EXISTS mod_hashes (
                    sha256 TEXT PRIMARY KEY REFERENCES mods(hash) ON DELETE CASCADE,
                    sha512 TEXT, sha1 TEXT, md5 TEXT, murmur2 INTEGER,
                    file_size INTEGER, computed_at TEXT
                );
                CREATE INDEX IF NOT EXISTS idx_mod_hashes_sha512 ON mod_hashes(sha512);
                CREATE INDEX IF NOT EXISTS idx_mod_hashes_murmur2 ON mod_hashes(murmur2);

                CREATE TABLE IF NOT EXISTS mod_sources (
                    mod_hash TEXT NOT NULL REFERENCES mods(hash) ON DELETE CASCADE,
                    source TEXT NOT NULL CHECK(source IN ('modrinth','curseforge')),
                    project_id TEXT NOT NULL, version_id TEXT, file_id TEXT, slug TEXT,
                    updated_at TEXT, PRIMARY KEY(mod_hash, source)
                );

                CREATE TABLE IF NOT EXISTS preset_snapshots (
                    id TEXT PRIMARY KEY,
                    preset_id TEXT NOT NULL REFERENCES presets(id) ON DELETE CASCADE,
                    label TEXT NOT NULL, reason TEXT NOT NULL,
                    mc_version TEXT, loader TEXT, created_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_snapshots_preset ON preset_snapshots(preset_id, created_at);
                CREATE TABLE IF NOT EXISTS modpack_rollbacks (
                    snapshot_id TEXT PRIMARY KEY REFERENCES preset_snapshots(id) ON DELETE CASCADE,
                    baseline TEXT NOT NULL,
                    target_revision TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS modpack_rollback_files (
                    snapshot_id TEXT REFERENCES modpack_rollbacks(snapshot_id) ON DELETE CASCADE,
                    rel_path TEXT NOT NULL,
                    target_hash TEXT,
                    original_mod TEXT REFERENCES mods(hash),
                    original_data BLOB,
                    PRIMARY KEY (snapshot_id, rel_path)
                );
                CREATE TABLE IF NOT EXISTS preset_snapshot_mods (
                    snapshot_id TEXT NOT NULL REFERENCES preset_snapshots(id) ON DELETE CASCADE,
                    mod_hash TEXT NOT NULL REFERENCES mods(hash) ON DELETE RESTRICT,
                    file_name TEXT NOT NULL, enabled INTEGER NOT NULL,
                    PRIMARY KEY(snapshot_id,mod_hash)
                );
                CREATE INDEX IF NOT EXISTS idx_snapshot_mod_hash ON preset_snapshot_mods(mod_hash);

                CREATE TABLE IF NOT EXISTS game_roots (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    path TEXT NOT NULL UNIQUE,
                    launcher_type TEXT NOT NULL DEFAULT 'custom',
                    auto_detected INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS custom_javas (
                    path TEXT PRIMARY KEY,
                    added_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS managed_javas (
                    id TEXT PRIMARY KEY,
                    major_version INTEGER NOT NULL,
                    full_version TEXT NOT NULL,
                    image_type TEXT NOT NULL,
                    arch TEXT NOT NULL,
                    vendor TEXT NOT NULL,
                    install_dir TEXT NOT NULL UNIQUE,
                    java_exe_path TEXT NOT NULL,
                    installed_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS accounts (
                    id TEXT PRIMARY KEY,
                    account_type TEXT NOT NULL,
                    username TEXT NOT NULL,
                    uuid TEXT NOT NULL,
                    xuid TEXT,
                    ms_refresh_token_enc TEXT,
                    mc_access_token_enc TEXT,
                    mc_token_expires_at TEXT,
                    skin_url TEXT,
                    has_avatar INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    last_used_at TEXT
                );

                CREATE UNIQUE INDEX IF NOT EXISTS idx_accounts_ms_uuid
                    ON accounts(account_type, uuid)
                    WHERE account_type = 'microsoft';
                ",
            )?;
            let mut stmt = conn.prepare("PRAGMA table_info(accounts)")?;
            let columns = stmt.query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            for column in ["auth_server_url", "auth_server_name", "client_token_enc", "prefetched_meta_b64"] {
                if !columns.iter().any(|name| name.eq_ignore_ascii_case(column)) {
                    conn.execute(&format!("ALTER TABLE accounts ADD COLUMN {column} TEXT"), [])?;
                }
            }
            conn.execute(
                "CREATE UNIQUE INDEX IF NOT EXISTS idx_accounts_yggdrasil_server_uuid
                 ON accounts(auth_server_url, uuid COLLATE NOCASE) WHERE account_type = 'yggdrasil'",
                [],
            )?;
            let has_supported_loaders: bool = {
                let mut stmt = conn.prepare("PRAGMA table_info(mods)")?;
                let cols = stmt.query_map([], |r| r.get::<_, String>(1))?;
                let mut found = false;
                for col in cols {
                    if col?.eq_ignore_ascii_case("supported_loaders_json") {
                        found = true;
                        break;
                    }
                }
                found
            };
            if !has_supported_loaders {
                conn.execute(
                    "ALTER TABLE mods ADD COLUMN supported_loaders_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )?;
            }
            Ok(())
        })
    }
}
