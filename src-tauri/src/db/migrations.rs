use crate::core::storage::normalize_dir_key;
use crate::error::{AppError, AppResult};
use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use std::fs;
use std::path::Path;

pub const CURRENT_SCHEMA_VERSION: i64 = 3;

fn check_supported(version: i64) -> AppResult<()> {
    if version > CURRENT_SCHEMA_VERSION {
        return Err(AppError::Other(format!(
            "数据库由新版 CraftShelf 创建，已拒绝降级写入以防数据损坏。\
             This database was created by a newer CraftShelf version (schema v{version}, \
             supported v{CURRENT_SCHEMA_VERSION}). Refusing downgrade writes to prevent corruption."
        )));
    }
    Ok(())
}

fn checked_version(conn: &Connection) -> AppResult<i64> {
    let header: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    check_supported(header)?;
    let has_audit: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
         WHERE type='table' AND name='schema_migrations' COLLATE NOCASE)",
        [],
        |r| r.get(0),
    )?;
    let audited = if has_audit {
        conn.query_row(
            "SELECT coalesce(max(version), 0) FROM schema_migrations",
            [],
            |r| r.get(0),
        )?
    } else {
        0
    };
    check_supported(audited)?;
    // If one marker is missing, replay the idempotent steps to restore it.
    Ok(header.min(audited))
}

pub(super) fn migrate(conn: &mut Connection) -> AppResult<()> {
    let version = checked_version(conn)?;
    if version == CURRENT_SCHEMA_VERSION {
        return Ok(());
    }

    // SQLite reports an empty filename for temporary and in-memory databases.
    let filename: String = conn.query_row(
        "SELECT file FROM pragma_database_list WHERE name='main'",
        [],
        |r| r.get(0),
    )?;
    if !filename.is_empty() && conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name NOT GLOB 'sqlite_*')",
        [], |r| r.get::<_, bool>(0),
    )? {
        backup_before_upgrade(conn, Path::new(&filename))?;
    }

    if version < 1 {
        apply_step(conn, 1, "CraftShelf 1.1 baseline", baseline)?;
    }
    if version < 2 {
        apply_step(
            conn,
            2,
            "Launch history and CAS cleanup failures",
            phase_seven,
        )?;
    }
    if version < 3 {
        apply_step(
            conn,
            3,
            "Per-preset target directory and per-directory active presets",
            phase_eight_preset_isolation,
        )?;
    }
    Ok(())
}

fn apply_step(
    conn: &mut Connection,
    version: i64,
    name: &str,
    apply: impl FnOnce(&Transaction<'_>) -> AppResult<()>,
) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another opener may have migrated the database while we made the backup.
    if checked_version(&tx)? >= version {
        return Ok(());
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;
    apply(&tx)?;
    tx.execute(
        "INSERT INTO schema_migrations(version, name, applied_at)
         VALUES (?1, ?2, CURRENT_TIMESTAMP) ON CONFLICT(version) DO NOTHING",
        params![version, name],
    )?;
    tx.pragma_update(None, "user_version", version)?;
    tx.commit()?;
    Ok(())
}

fn backup_before_upgrade(conn: &Connection, path: &Path) -> AppResult<()> {
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| AppError::InvalidInput("无效的数据库文件名".into()))?;
    let dir = path.with_file_name("db_backups");
    fs::create_dir_all(&dir)?;
    let timestamp = chrono::Utc::now().format("%Y%m%d%H%M%S%9f");
    let backup = dir.join(format!(
        "{filename}.pre-v{CURRENT_SCHEMA_VERSION}.{timestamp}.bak"
    ));
    let dest = backup
        .to_str()
        .ok_or_else(|| AppError::InvalidInput("无效的备份路径".into()))?;
    // Reserve our own empty file so failure cleanup can never remove an older backup.
    fs::File::create_new(&backup)?;
    if let Err(err) = conn
        .execute("VACUUM INTO ?1", [dest])
        .map_err(AppError::from)
        .and_then(|_| verify_backup(&backup))
    {
        let _ = fs::remove_file(&backup);
        return Err(AppError::Other(format!(
            "数据库升级前备份失败 / Pre-upgrade backup failed: {err}"
        )));
    }
    prune_backups(&dir, filename, &backup)
}

fn verify_backup(path: &Path) -> AppResult<()> {
    let backup = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let result: String = backup.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if result != "ok" {
        return Err(AppError::Other(format!(
            "Backup integrity_check failed: {result}"
        )));
    }
    Ok(())
}

fn prune_backups(dir: &Path, filename: &str, newest: &Path) -> AppResult<()> {
    let prefix = format!("{filename}.pre-v");
    let mut previous = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() || entry.path() == newest {
            continue;
        }
        let name = entry.file_name();
        let Some((version, timestamp)) = name
            .to_str()
            .and_then(|s| s.strip_prefix(&prefix))
            .and_then(|s| s.strip_suffix(".bak"))
            .and_then(|s| s.split_once('.'))
        else {
            continue;
        };
        if version.parse::<u32>().is_ok()
            && timestamp.len() == 23
            && timestamp.bytes().all(|b| b.is_ascii_digit())
        {
            previous.push((timestamp.to_owned(), entry.path()));
        }
    }
    // Keep the verified snapshot even if the system clock moved backwards.
    previous.sort_unstable();
    for (_, path) in previous.into_iter().rev().skip(4) {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn phase_seven(tx: &Transaction<'_>) -> AppResult<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS instance_launch_history (
            id INTEGER PRIMARY KEY,
            instance_id TEXT NOT NULL,
            launched_at TEXT NOT NULL,
            finished_at TEXT,
            exit_code INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_instance_launch_history
            ON instance_launch_history(instance_id, launched_at);
        CREATE TABLE IF NOT EXISTS cas_gc_failures (
            hash TEXT PRIMARY KEY NOT NULL,
            last_error TEXT NOT NULL,
            last_attempt_at TEXT NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 1
        );",
    )?;
    Ok(())
}

fn phase_eight_preset_isolation(tx: &Transaction<'_>) -> AppResult<()> {
    let has_target: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('presets')
                       WHERE name = 'target_mods_dir' COLLATE NOCASE)",
        [],
        |row| row.get(0),
    )?;
    if !has_target {
        tx.execute("ALTER TABLE presets ADD COLUMN target_mods_dir TEXT", [])?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS dir_active_presets (
            dir_key TEXT PRIMARY KEY,
            mods_dir TEXT NOT NULL,
            preset_id TEXT NOT NULL REFERENCES presets(id) ON DELETE CASCADE,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_dir_active_presets_preset
            ON dir_active_presets(preset_id);",
    )?;

    let mut bind = tx.prepare(
        "UPDATE presets SET target_mods_dir = ?1 WHERE id = ?2
         AND (target_mods_dir IS NULL OR trim(target_mods_dir) = '')",
    )?;
    let mut packs = tx.prepare(
        "SELECT preset_id, version_dir, updated_at FROM installed_modpacks
         WHERE preset_id IS NOT NULL AND version_dir IS NOT NULL AND trim(version_dir) <> ''",
    )?;
    let mut rows = packs.query([])?;
    while let Some(row) = rows.next()? {
        let preset_id: String = row.get(0)?;
        let version_dir: String = row.get(1)?;
        let updated_at: String = row.get(2)?;
        let mods_dir = Path::new(&version_dir).join("mods");
        let dir_key = normalize_dir_key(&mods_dir);
        let mods_dir = mods_dir.to_string_lossy();
        bind.execute(params![mods_dir, preset_id])?;
        tx.execute(
            "INSERT OR IGNORE INTO dir_active_presets(dir_key, mods_dir, preset_id, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![dir_key, mods_dir, preset_id, updated_at],
        )?;
    }

    // The user's last selection takes precedence over a pack in the same directory.
    let legacy = tx
        .query_row(
            "SELECT d.value, p.id FROM settings d
             JOIN settings a ON a.key = 'active_preset_id'
             JOIN presets p ON p.id = a.value
             WHERE d.key = 'game_mods_dir' AND trim(d.value) <> '' AND trim(a.value) <> ''",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    if let Some((mods_dir, preset_id)) = legacy {
        let dir_key = normalize_dir_key(Path::new(&mods_dir));
        bind.execute(params![mods_dir, preset_id])?;
        tx.execute(
            "INSERT INTO dir_active_presets(dir_key, mods_dir, preset_id, updated_at)
             VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP)
             ON CONFLICT(dir_key) DO UPDATE SET mods_dir = excluded.mods_dir,
                 preset_id = excluded.preset_id, updated_at = excluded.updated_at",
            params![dir_key, mods_dir, preset_id],
        )?;
    }
    Ok(())
}

fn baseline(tx: &Transaction<'_>) -> AppResult<()> {
    tx.execute_batch(BASELINE_SQL)?;
    for (table, column, definition) in [
        ("accounts", "auth_server_url", "TEXT"),
        ("accounts", "auth_server_name", "TEXT"),
        ("accounts", "client_token_enc", "TEXT"),
        ("accounts", "prefetched_meta_b64", "TEXT"),
        (
            "mods",
            "supported_loaders_json",
            "TEXT NOT NULL DEFAULT '[]'",
        ),
    ] {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2 COLLATE NOCASE)",
            [table, column],
            |r| r.get(0),
        )?;
        if !exists {
            tx.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
                [],
            )?;
        }
    }
    tx.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_accounts_yggdrasil_server_uuid
         ON accounts(auth_server_url, uuid COLLATE NOCASE) WHERE account_type = 'yggdrasil'",
        [],
    )?;
    Ok(())
}

const BASELINE_SQL: &str = "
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
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use rusqlite::types::Value;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn rows(conn: &Connection, sql: &str) -> AppResult<Vec<Vec<Value>>> {
        let mut stmt = conn.prepare(sql)?;
        let columns = stmt.column_count();
        let rows = stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn assert_current(conn: &Connection) -> AppResult<()> {
        assert_eq!(checked_version(conn)?, CURRENT_SCHEMA_VERSION);
        assert_eq!(
            rows(
                conn,
                "SELECT version FROM schema_migrations
                        WHERE name <> '' AND datetime(applied_at) IS NOT NULL ORDER BY version"
            )?,
            vec![
                vec![Value::Integer(1)],
                vec![Value::Integer(2)],
                vec![Value::Integer(3)]
            ],
        );
        assert!(rows(conn, "PRAGMA foreign_key_check")?.is_empty());
        assert!(rows(conn, "SELECT * FROM instance_launch_history")?.is_empty());
        assert!(rows(conn, "SELECT * FROM cas_gc_failures")?.is_empty());
        Ok(())
    }

    #[test]
    fn new_database_needs_no_backup() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("new.db");
        for _ in 0..2 {
            Database::open(&path)?.with_conn(|conn| assert_current(conn))?;
            assert!(!dir.path().join("db_backups").exists());
        }
        Database::open(Path::new(":memory:"))?.with_conn(|conn| assert_current(conn))
    }

    type Snapshot = BTreeMap<String, Vec<Vec<Value>>>;

    fn snapshot(conn: &Connection) -> AppResult<Snapshot> {
        let mut data = Snapshot::new();
        for table in [
            "settings",
            "accounts",
            "presets",
            "mods",
            "preset_mods",
            "mod_sources",
            "mod_hashes",
            "preset_snapshots",
            "preset_snapshot_mods",
            "installed_modpacks",
            "modpack_rollbacks",
            "modpack_rollback_files",
            "game_roots",
            "custom_javas",
            "managed_javas",
        ] {
            let values = rows(conn, &format!("SELECT * FROM {table} ORDER BY rowid"))?;
            assert!(!values.is_empty(), "{table} fixture is empty");
            data.insert(table.to_owned(), values);
        }
        Ok(data)
    }

    fn legacy_fixture(path: &Path, v11: bool) -> AppResult<Snapshot> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA user_version = 0;")?;
        conn.execute_batch(BASELINE_SQL)?;
        if v11 {
            conn.execute_batch(
                "ALTER TABLE accounts ADD COLUMN auth_server_url TEXT;
                 ALTER TABLE accounts ADD COLUMN auth_server_name TEXT;
                 ALTER TABLE accounts ADD COLUMN client_token_enc TEXT;
                 ALTER TABLE accounts ADD COLUMN prefetched_meta_b64 TEXT;
                 CREATE UNIQUE INDEX idx_accounts_yggdrasil_server_uuid
                     ON accounts(auth_server_url, uuid COLLATE NOCASE) WHERE account_type='yggdrasil';
                 INSERT INTO accounts (id, account_type, username, uuid, created_at, updated_at,
                     auth_server_url, auth_server_name, client_token_enc, prefetched_meta_b64)
                     VALUES ('y', 'yggdrasil', 'Alex', 'uuid-y', 'then', 'now',
                             'https://auth.example', 'Server', 'encrypted', 'e30=');",
            )?;
        } else {
            conn.execute_batch("ALTER TABLE mods DROP COLUMN supported_loaders_json;")?;
        }
        conn.execute_batch(
            "INSERT INTO settings VALUES ('theme', 'dark');
             INSERT INTO accounts (id, account_type, username, uuid, xuid, ms_refresh_token_enc,
                 mc_access_token_enc, mc_token_expires_at, skin_url, has_avatar, created_at, updated_at, last_used_at)
                 VALUES ('m', 'microsoft', '玩家', 'uuid-m', 'xuid', 'refresh', 'access',
                         'later', 'skin', 1, 'then', 'now', 'today');
             INSERT INTO presets VALUES ('p', 'Preset', 'test', '1.20', 'fabric', '#abc123', 'a', 'b');
             INSERT INTO mods (hash, mod_id, name, version, description, authors_json, loader,
                 mc_version, license, homepage, sources, file_size, default_file_name,
                 has_icon, dependencies_json, imported_at)
                 VALUES ('hash', 'mod', 'Test', '1', 'desc', '[\"作者\"]', 'fabric', '1.20',
                         'MIT', 'home', 'src', 4096, 'test.jar', 1, '[]', 'now');
             INSERT INTO preset_mods VALUES ('p', 'hash', 'test.jar', 0, 'now');
             INSERT INTO mod_sources VALUES ('hash', 'modrinth', 'project', 'v', NULL, 'slug', 'now');
             INSERT INTO mod_hashes VALUES ('hash', 'sha512', 'sha1', 'md5', 4294967295, 4096, 'now');
             INSERT INTO preset_snapshots VALUES ('s', 'p', 'snapshot', 'manual', '1.20', 'fabric', 'now');
             INSERT INTO preset_snapshot_mods VALUES ('s', 'hash', 'old.jar', 1);
             INSERT INTO installed_modpacks VALUES ('pack', 'p', NULL, 'Test Pack', '1', 'mrpack',
                 'modrinth', 'project', 'v', '1.20', 'fabric', '0.15', '[]', '{}', 'then', 'now');
             INSERT INTO modpack_rollbacks VALUES ('s', 'baseline', 'revision');
             INSERT INTO modpack_rollback_files VALUES ('s', 'mods/old.jar', 'new', 'hash', NULL),
                 ('s', 'config/test.bin', NULL, NULL, X'00FF0180');
             INSERT INTO game_roots VALUES ('r', 'Root', '/game', 'custom', 1, 'then');
             INSERT INTO custom_javas VALUES ('/custom/java', 'now');
             INSERT INTO managed_javas VALUES ('j', 21, '21.0.1', 'jdk', 'x64', 'vendor',
                 '/jdk', '/jdk/bin/java', 'then');",
        )?;
        if v11 {
            conn.execute(
                "UPDATE mods SET supported_loaders_json='[\"fabric\",\"quilt\"]'",
                [],
            )?;
        }
        snapshot(&conn)
    }

    fn backup_files(dir: &Path) -> AppResult<Vec<PathBuf>> {
        let mut paths = fs::read_dir(dir.join("db_backups"))?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<Result<Vec<_>, _>>()?;
        paths.sort();
        Ok(paths)
    }

    fn upgrade_fixture(v11: bool) -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("legacy.db");
        // Keep the WAL open so the backup must include uncheckpointed fixture writes.
        let writer = Connection::open(&path)?;
        writer.execute_batch("PRAGMA journal_mode = WAL;")?;
        let mut expected = legacy_fixture(&path, v11)?;
        let db = Database::open(&path)?;
        drop(writer);
        let backups = backup_files(dir.path())?;
        assert_eq!(backups.len(), 1);
        assert!(backups[0]
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("legacy.db.pre-v3."));
        let backup = Connection::open_with_flags(&backups[0], OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        assert_eq!(
            rows(&backup, "PRAGMA integrity_check")?,
            vec![vec![Value::Text("ok".into())]]
        );
        assert_eq!(
            rows(&backup, "PRAGMA user_version")?,
            vec![vec![Value::Integer(0)]]
        );
        assert!(rows(
            &backup,
            "SELECT name FROM sqlite_master WHERE name='schema_migrations'"
        )?
        .is_empty());
        assert_eq!(snapshot(&backup)?, expected);

        // ALTER TABLE appends the new fields after all pre-existing values.
        for preset in expected.get_mut("presets").unwrap() {
            preset.push(Value::Null);
        }
        if !v11 {
            for account in expected.get_mut("accounts").unwrap() {
                account.extend(vec![Value::Null; 4]);
            }
            for item in expected.get_mut("mods").unwrap() {
                item.push(Value::Text("[]".into()));
            }
        }
        let check = |conn: &mut Connection| {
            assert_current(conn)?;
            assert!(rows(conn, "SELECT * FROM dir_active_presets")?.is_empty());
            assert_eq!(snapshot(conn)?, expected);
            rows(conn, "SELECT * FROM schema_migrations ORDER BY version")
        };
        let audit = db.with_conn(check)?;
        drop(db);
        assert_eq!(Database::open(&path)?.with_conn(check)?, audit);
        assert_eq!(backup_files(dir.path())?, backups);
        Ok(())
    }

    #[test]
    fn v2_to_v3_backfills_modpacks_and_legacy_active_preset() -> AppResult<()> {
        let mut conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON")?;
        apply_step(&mut conn, 1, "baseline", baseline)?;
        apply_step(&mut conn, 2, "phase seven", phase_seven)?;
        conn.execute_batch(
            "INSERT INTO presets(id, name, created_at, updated_at) VALUES
                ('A', 'Pack A', 'then', 'now'), ('B', 'Pack B', 'then', 'now'),
                ('C', 'Unbound', 'then', 'now'), ('old', 'Original', 'then', 'now'),
                ('legacy', 'Selected', 'then', 'now');
             INSERT INTO installed_modpacks(id, preset_id, version_dir, pack_name, pack_version,
                format, mod_baseline_json, override_baseline_json, installed_at, updated_at) VALUES
                ('a', 'A', '/mc/versions/PackA', 'A', '1', 'mrpack', '[]', '{}', 'then', 'now'),
                ('b', 'B', '/mc/versions/PackB', 'B', '1', 'mrpack', '[]', '{}', 'then', 'now'),
                ('o', 'old', '/mc', 'Old', '1', 'mrpack', '[]', '{}', 'then', 'now');
             INSERT INTO settings VALUES ('game_mods_dir', '/mc/mods'), ('active_preset_id', 'legacy');",
        )?;
        migrate(&mut conn)?;
        assert_current(&conn)?;
        for (id, dir) in [
            ("A", Path::new("/mc/versions/PackA").join("mods")),
            ("B", Path::new("/mc/versions/PackB").join("mods")),
            ("legacy", PathBuf::from("/mc/mods")),
        ] {
            let (target, active, updated): (String, String, String) = conn.query_row(
                "SELECT p.target_mods_dir, d.mods_dir, d.updated_at FROM presets p
                 JOIN dir_active_presets d ON d.preset_id = p.id
                 WHERE p.id = ?1 AND d.dir_key = ?2",
                params![id, normalize_dir_key(&dir)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(target, dir.to_string_lossy());
            assert_eq!(active, target);
            if id != "legacy" {
                assert_eq!(updated, "now");
            }
        }
        assert_eq!(rows(&conn, "SELECT * FROM dir_active_presets")?.len(), 3);
        assert_eq!(
            rows(&conn, "SELECT target_mods_dir FROM presets WHERE id = 'C'")?,
            vec![vec![Value::Null]]
        );
        Ok(())
    }

    #[test]
    fn legacy_v1_0_preserves_all_rows_and_verified_backup() -> AppResult<()> {
        upgrade_fixture(false)
    }

    #[test]
    fn legacy_v1_1_preserves_all_rows_and_verified_backup() -> AppResult<()> {
        upgrade_fixture(true)
    }

    #[test]
    fn either_newer_marker_refuses_writes_before_wal_or_backup() -> AppResult<()> {
        for marker in [
            "PRAGMA user_version = 999;",
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);
             INSERT INTO schema_migrations VALUES (999, 'future', CURRENT_TIMESTAMP);",
        ] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("future.db");
            let conn = Connection::open(&path)?;
            conn.execute_batch("PRAGMA journal_mode = DELETE; CREATE TABLE future(data TEXT);
                                INSERT INTO future VALUES ('keep');")?;
            conn.execute_batch(marker)?;
            drop(conn);
            let before = fs::read(&path)?;
            assert!(matches!(Database::open(&path), Err(AppError::Other(msg))
                if msg.contains("newer CraftShelf") && msg.contains("999")));
            assert_eq!(fs::read(&path)?, before);
            assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        }
        Ok(())
    }

    #[test]
    fn failed_backup_blocks_upgrade() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("legacy.db");
        legacy_fixture(&path, false)?;
        let before = fs::read(&path)?;
        fs::write(dir.path().join("db_backups"), b"occupied")?;
        assert!(Database::open(&path).is_err());
        assert_eq!(fs::read(&path)?, before);
        Ok(())
    }

    #[test]
    fn failed_integrity_check_blocks_upgrade_and_discards_backup() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("invalid.db");
        // Simulate a damaged legacy schema with a NULL in a NOT NULL column.
        // SQLite omits CHECK constraints when parsing a read-only database.
        Connection::open(&path)?.execute_batch(
            "CREATE TABLE legacy(id INTEGER PRIMARY KEY, source TEXT);
             INSERT INTO legacy VALUES (1, NULL);
             PRAGMA writable_schema = ON;
             UPDATE sqlite_schema SET sql='CREATE TABLE legacy(id INTEGER PRIMARY KEY, source TEXT NOT NULL)'
             WHERE name='legacy';
             PRAGMA writable_schema = OFF;",
        )?;
        assert!(verify_backup(&path).is_err());
        let before = fs::read(&path)?;
        let err = Database::open(&path)
            .err()
            .expect("invalid backup accepted");
        assert!(err.to_string().contains("integrity_check"), "{err}");
        assert_eq!(fs::read(&path)?, before);
        assert!(backup_files(dir.path())?.is_empty());
        Ok(())
    }

    #[test]
    fn retention_only_prunes_old_backups_for_the_same_database() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("legacy.db");
        let backups = dir.path().join("db_backups");
        fs::create_dir(&backups)?;
        let old = |n| backups.join(format!("legacy.db.pre-v1.{n:023}.bak"));
        for n in 1..=6 {
            fs::write(old(n), [])?;
        }
        let unrelated = backups.join("other.db.pre-v1.00000000000000000000001.bak");
        fs::write(&unrelated, [])?;
        legacy_fixture(&path, true)?;
        Database::open(&path)?;
        assert_eq!(backup_files(dir.path())?.len(), 6);
        assert!(unrelated.exists());
        for n in 1..=6 {
            assert_eq!(old(n).exists(), n > 2);
        }
        Ok(())
    }

    #[test]
    fn failed_commit_rolls_back_schema_audit_and_header_then_resumes() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("partial.db");
        let mut conn = Connection::open(&path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON")?;
        apply_step(&mut conn, 1, "baseline", baseline)?;
        // Fail at COMMIT, after both version markers have been updated.
        let result = apply_step(&mut conn, 2, "broken", |tx| {
            tx.execute_batch(
                "CREATE TABLE broken(preset_id TEXT REFERENCES presets(id) DEFERRABLE INITIALLY DEFERRED);
                 INSERT INTO broken VALUES ('missing');",
            )?;
            Ok(())
        });
        assert!(
            matches!(result, Err(AppError::Db(err)) if err.to_string().contains("FOREIGN KEY"))
        );
        assert!(conn.is_autocommit());
        assert!(rows(&conn, "SELECT name FROM sqlite_master WHERE name='broken'")?.is_empty());
        assert_eq!(
            rows(&conn, "PRAGMA user_version")?,
            vec![vec![Value::Integer(1)]]
        );
        assert_eq!(
            rows(&conn, "SELECT version FROM schema_migrations")?,
            vec![vec![Value::Integer(1)]]
        );
        drop(conn);
        Database::open(&path)?.with_conn(|conn| assert_current(conn))?;
        assert_eq!(backup_files(dir.path())?.len(), 1);
        Ok(())
    }
}
