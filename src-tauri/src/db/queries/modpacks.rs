use crate::db::Database;
use crate::error::{AppError, AppResult};
use rusqlite::{params, OptionalExtension};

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
