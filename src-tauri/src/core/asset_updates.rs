//! Non-mod ZIP provenance, compatibility checks and protected updates.
use super::{
    app_config,
    download_scheduler::{DownloadRequest, DownloadScheduler, ExpectedHash},
    fs_safety::{safe_join, sanitize_single_filename},
    game_launcher::RunningGameRegistry,
    instance_assets::{Instance, Kind},
    marketplace,
    modpack::{
        hash::{compute_file_hashes, FileHashes},
        remote,
    },
    storage::{normalize_path_for_compare, paths_equal},
};
use crate::{
    db::Database,
    error::{AppError, AppResult},
};
use chrono::Utc;
use reqwest::{Client, RequestBuilder};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetUpdateKind {
    Shaderpacks,
    Resourcepacks,
    Datapacks,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetUpdateChannel {
    #[default]
    Release,
    Beta,
    Alpha,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetUpdateStatus {
    UpdateAvailable,
    UpToDate,
    LocallyModified,
    Untracked,
    UnsupportedDir,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckAssetUpdatesRequest {
    pub game_dir: String,
    pub kind: AssetUpdateKind,
    pub save_name: Option<String>,
    pub mc_version: Option<String>,
    pub channel: Option<AssetUpdateChannel>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetUpdateEntry {
    pub file_name: String,
    pub display_name: String,
    pub kind: AssetUpdateKind,
    pub save_name: Option<String>,
    pub status: AssetUpdateStatus,
    pub current_sha256: String,
    pub source: Option<String>,
    pub project_id: Option<String>,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub latest_version_id: Option<String>,
    pub latest_file_name: Option<String>,
    pub file_size: Option<u64>,
    pub changelog_preview: Option<String>,
    pub can_auto_update: bool,
    pub requires_world_backup: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetUpdateCheckReport {
    pub checked_at: String,
    pub game_dir: String,
    pub kind: AssetUpdateKind,
    pub save_name: Option<String>,
    pub mc_version: Option<String>,
    pub entries: Vec<AssetUpdateEntry>,
    pub update_available_count: usize,
    pub locally_modified_count: usize,
    pub untracked_count: usize,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyAssetUpdateItem {
    pub file_name: String,
    pub expected_current_sha256: String,
    pub source: String,
    pub project_id: String,
    pub target_version_id: String,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyAssetUpdatesRequest {
    pub game_dir: String,
    pub kind: AssetUpdateKind,
    pub save_name: Option<String>,
    pub items: Vec<ApplyAssetUpdateItem>,
    #[serde(default = "default_true")]
    pub backup_world_first: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetUpdateOutcomeItem {
    pub file_name: String,
    pub new_file_name: Option<String>,
    pub status: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyAssetUpdatesResult {
    pub updated_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub world_backup_file: Option<String>,
    pub items: Vec<AssetUpdateOutcomeItem>,
}

const SOURCES: &str = "non_mod_asset_sources_v1";
const MODIFIED: &str = "文件内容自安装或检查后已变更，CraftShelf 不会覆盖本地修改";
const UNKNOWN: &str = "无法通过安装记录或 Modrinth 精确哈希验证来源，已跳过";
const DIRECTORY: &str = "文件夹形态资源包不支持自动哈希更新";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrackedAssetSource {
    source: String,
    project_id: String,
    version_id: String,
    file_name: String,
    installed_sha256: String,
    installed_sha512: String,
    kind: AssetUpdateKind,
    recorded_at: String,
}

type Sources = BTreeMap<String, TrackedAssetSource>;

fn invalid(msg: &str) -> AppError {
    AppError::InvalidInput(msg.into())
}

fn validate_ids(source: &str, project: &str, version: &str) -> AppResult<()> {
    let valid = |s: &str| {
        !s.is_empty()
            && match source {
                "modrinth" => s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                "curseforge" => s.parse::<u64>().is_ok_and(|n| n > 0 && n.to_string() == s),
                _ => false,
            }
    };
    if !valid(project) || !valid(version) {
        return Err(invalid("无效平台、项目或版本 ID"));
    }
    Ok(())
}

fn zip_name(name: &str) -> Option<&str> {
    let base = name.strip_suffix(".disabled").unwrap_or(name);
    base.to_ascii_lowercase().ends_with(".zip").then_some(base)
}

fn regular(path: &Path) -> AppResult<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid("拒绝访问重解析点"));
        }
    }
    if !meta.is_file() {
        return Err(invalid("仅支持普通 ZIP 文件"));
    }
    Ok(meta)
}

fn asset_key(dir: &Path, name: &str) -> String {
    // NUL cannot occur in either component and is escaped by JSON.
    format!(
        "{}\0{}",
        normalize_path_for_compare(dir).to_string_lossy(),
        name.to_lowercase()
    )
}

fn load_sources(db: &Database) -> AppResult<Sources> {
    Ok(serde_json::from_str(
        &db.get_setting(SOURCES)?.unwrap_or_else(|| "{}".into()),
    )?)
}

fn tracked<'a>(sources: &'a Sources, dir: &Path, name: &str) -> Option<&'a TrackedAssetSource> {
    sources.get(&asset_key(dir, name)).or_else(|| {
        // Instance::toggle renames the same archive without an install hook.
        let alternate = name
            .strip_suffix(".disabled")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{name}.disabled"));
        if dir.join(&alternate).try_exists().ok()? {
            return None;
        }
        sources.get(&asset_key(dir, &alternate))
    })
}

impl TrackedAssetSource {
    fn matches(&self, hashes: &FileHashes, kind: AssetUpdateKind) -> bool {
        self.kind == kind
            && self.installed_sha256 == hashes.sha256
            && self.installed_sha512 == hashes.sha512
    }
}

pub fn record_installed_asset_source(
    db: &Database,
    target_file: &Path,
    kind: AssetUpdateKind,
    source: &str,
    project_id: &str,
    version_id: &str,
) -> AppResult<()> {
    validate_ids(source, project_id, version_id)?;
    regular(target_file)?;
    let name = target_file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("资源文件名无效"))?;
    sanitize_single_filename(name)?;
    zip_name(name).ok_or_else(|| invalid("仅支持 ZIP 资源"))?;
    let h = compute_file_hashes(target_file)?;
    let record = TrackedAssetSource {
        source: source.into(),
        project_id: project_id.into(),
        version_id: version_id.into(),
        file_name: name.into(),
        installed_sha256: h.sha256,
        installed_sha512: h.sha512,
        kind,
        recorded_at: Utc::now().to_rfc3339(),
    };
    store_source(db, target_file, record, None, || Ok(()))
}

// Serialize read-modify-write with other marketplace installs, including other connections.
fn store_source(
    db: &Database,
    path: &Path,
    record: TrackedAssetSource,
    previous: Option<(&str, Option<&TrackedAssetSource>)>,
    publish: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    let dir = path
        .parent()
        .ok_or_else(|| invalid("资源目录无效"))?
        .canonicalize()?;
    db.with_conn(|conn| {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let raw: Option<String> = tx
            .query_row(
                "SELECT value FROM settings WHERE key=?1",
                [SOURCES],
                |row| row.get(0),
            )
            .optional()?;
        let mut all: Sources = serde_json::from_str(raw.as_deref().unwrap_or("{}"))?;
        if let Some((name, expected)) = previous {
            if tracked(&all, &dir, name) != expected {
                return Err(AppError::Conflict("下载期间资源来源发生变化".into()));
            }
            if let Some(old) = expected {
                all.remove(&asset_key(&dir, &old.file_name));
            }
        }
        all.insert(asset_key(&dir, &record.file_name), record);
        tx.execute(
            "INSERT INTO settings(key,value) VALUES (?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [SOURCES, &serde_json::to_string(&all)?],
        )?;
        publish()?;
        tx.commit()
            .map_err(|e| AppError::Other(format!("文件已安装，但保存来源记录失败：{e}")))?;
        Ok(())
    })
}

struct Scope {
    instance: Instance,
    kind: AssetUpdateKind,
    dir: PathBuf,
}

impl Scope {
    fn open(
        db: &Database,
        path: &str,
        kind: AssetUpdateKind,
        save: Option<&str>,
    ) -> AppResult<Self> {
        let instance = Instance::open(Path::new(path))?;
        if !db.list_saved_game_roots()?.iter().any(|root| {
            Path::new(&root.path)
                .canonicalize()
                .is_ok_and(|p| paths_equal(&p, &instance.root))
        }) {
            return Err(invalid("请选择已登记的游戏根目录或其版本目录"));
        }
        let dir = if let Some(name) = save {
            if kind != AssetUpdateKind::Datapacks {
                return Err(invalid("只有数据包可指定存档"));
            }
            sanitize_single_filename(name)?;
            safe_join(&instance.game_dir, &format!("saves/{name}/datapacks"))?
        } else {
            safe_join(
                &instance.game_dir,
                match kind {
                    AssetUpdateKind::Shaderpacks => "shaderpacks",
                    AssetUpdateKind::Resourcepacks => "resourcepacks",
                    AssetUpdateKind::Datapacks => "datapacks",
                },
            )?
        };
        let scope = Self {
            instance,
            kind,
            dir,
        };
        scope.check_dir()?;
        Ok(scope)
    }

    fn check_dir(&self) -> AppResult<()> {
        let mut cursor = self.dir.as_path();
        loop {
            match fs::symlink_metadata(cursor) {
                Ok(m) => {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        if m.file_attributes() & 0x400 != 0 {
                            return Err(invalid("拒绝访问重解析点"));
                        }
                    }
                    if !m.is_dir() {
                        return Err(invalid("拒绝访问链接或非目录资源路径"));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
            if cursor == self.instance.root {
                break;
            }
            cursor = cursor.parent().ok_or_else(|| invalid("资源目录越界"))?;
        }
        Ok(())
    }

    fn ensure_stopped(&self, running: &RunningGameRegistry) -> AppResult<()> {
        if self.kind == AssetUpdateKind::Datapacks
            && running
                .list()
                .iter()
                .any(|g| paths_equal(Path::new(&g.game_dir), &self.instance.game_dir))
        {
            return Err(AppError::GameRunning("请先关闭游戏再更新数据包".into()));
        }
        Ok(())
    }
}

struct Api<'a> {
    db: &'a Database,
    scheduler: &'a DownloadScheduler,
    client: Client,
    #[cfg(test)]
    api_base_override: Option<String>,
}

fn required<'a>(v: &'a Value, key: &str) -> AppResult<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other(format!("平台缺少 {key}")))
}

async fn fetch(request: RequestBuilder) -> AppResult<Value> {
    request
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(marketplace::network_error)?
        .json()
        .await
        .map_err(marketplace::network_error)
}

fn mr_match(doc: &Value, sha: &str) -> bool {
    doc["files"].as_array().is_some_and(|files| {
        files.iter().any(|f| {
            f["hashes"]["sha512"]
                .as_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(sha))
                && f["filename"]
                    .as_str()
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".zip"))
        })
    })
}

fn belongs(doc: &Value, source: &str, project: &str) -> bool {
    match source {
        "modrinth" => doc["project_id"] == project,
        "curseforge" => doc["modId"]
            .as_u64()
            .is_some_and(|id| id.to_string() == project),
        _ => false,
    }
}

fn version_id(doc: &Value) -> AppResult<String> {
    match doc["id"].as_u64() {
        Some(id) => Ok(id.to_string()),
        None => Ok(required(doc, "id")?.into()),
    }
}

fn contains(list: &Value, item: &str) -> bool {
    list.as_array().is_some_and(|arr| {
        arr.iter()
            .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(item)))
    })
}

fn compatible(
    doc: &Value,
    source: &str,
    kind: AssetUpdateKind,
    mc: &str,
    channel: AssetUpdateChannel,
) -> bool {
    let (versions, release) = if source == "modrinth" {
        let loaders: &[&str] = match kind {
            AssetUpdateKind::Shaderpacks => &["iris", "optifine", "canvas", "vanilla", "minecraft"],
            AssetUpdateKind::Resourcepacks => &["minecraft"],
            AssetUpdateKind::Datapacks => &["datapack"],
        };
        if !loaders.iter().any(|l| contains(&doc["loaders"], l)) {
            return false;
        }
        (&doc["game_versions"], doc["version_type"].as_str())
    } else {
        if doc["isAvailable"] == false {
            return false;
        }
        (
            &doc["gameVersions"],
            match doc["releaseType"].as_u64() {
                Some(1) => Some("release"),
                Some(2) => Some("beta"),
                Some(3) => Some("alpha"),
                _ => None,
            },
        )
    };
    (mc.is_empty() || contains(versions, mc))
        && match release {
            Some("release") => true,
            Some("beta") => channel != AssetUpdateChannel::Release,
            Some("alpha") => channel == AssetUpdateChannel::Alpha,
            _ => false,
        }
}

fn label(doc: &Value) -> AppResult<&str> {
    required(
        doc,
        if doc.get("modId").is_some() {
            "displayName"
        } else {
            "version_number"
        },
    )
}

fn published(doc: &Value) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(
        doc.get("date_published")
            .or_else(|| doc.get("fileDate"))?
            .as_str()?,
    )
    .ok()
}

fn newer(old: &Value, new: &Value) -> AppResult<bool> {
    if old["id"] == new["id"] {
        return Ok(false);
    }
    let later = published(old).zip(published(new)).map(|(a, b)| b > a);
    if later == Some(false) {
        return Ok(false);
    }
    let (a, b) = (label(old)?.trim(), label(new)?.trim());
    let semver = |s: &str| semver::Version::parse(s.trim_start_matches('v')).ok();
    if let (Some(a), Some(b)) = (semver(a), semver(b)) {
        return Ok(b.cmp_precedence(&a).is_gt());
    }
    if a.eq_ignore_ascii_case(b) {
        return Ok(false);
    }
    let natural = |v: &str| {
        let numbers = |s: &str| {
            s.split(|c: char| !c.is_ascii_digit())
                .filter_map(|s| s.parse::<u64>().ok())
                .collect::<Vec<_>>()
        };
        let lower = v.to_ascii_lowercase();
        for (rank, stage) in ["alpha", "beta", "rc"].iter().enumerate() {
            if let Some((base, suffix)) = lower.rsplit_once(*stage) {
                let base = numbers(base);
                if !base.is_empty() && !suffix.starts_with(char::is_alphabetic) {
                    return (base, rank, numbers(suffix));
                }
            }
        }
        (numbers(v), 3, Vec::new())
    };
    let (a, b) = (natural(a), natural(b));
    Ok(if !a.0.is_empty() && !b.0.is_empty() && a != b {
        b > a
    } else {
        later == Some(true)
    })
}

struct Target {
    name: String,
    url: String,
    size: u64,
    hash: ExpectedHash,
}

impl Target {
    fn parse(doc: &Value, source: &str) -> AppResult<Self> {
        let (name, url, size, hash) = if source == "modrinth" {
            let file = doc["files"]
                .as_array()
                .and_then(|files| {
                    files
                        .iter()
                        .find(|f| f["primary"] == true)
                        .or_else(|| files.first())
                })
                .ok_or_else(|| invalid("版本缺少主文件"))?;
            (
                required(file, "filename")?,
                required(file, "url")?.to_owned(),
                file["size"].as_u64(),
                ExpectedHash::Sha512(required(&file["hashes"], "sha512")?.into()),
            )
        } else {
            let name = required(doc, "fileName")?;
            let id = doc["id"].as_u64().ok_or_else(|| invalid("无效文件 ID"))?;
            let url = doc["downloadUrl"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| marketplace::curseforge_cdn_fallback(id, name));
            let sha1 = doc["hashes"]
                .as_array()
                .and_then(|hashes| hashes.iter().find(|h| h["algo"] == 1))
                .and_then(|v| v["value"].as_str())
                .ok_or_else(|| invalid("缺少 SHA-1"))?;
            (
                name,
                url,
                doc["fileLength"].as_u64(),
                ExpectedHash::Sha1(sha1.into()),
            )
        };
        marketplace::validate_filename(name)?;
        sanitize_single_filename(name)?;
        marketplace::validate_url(&url)?;
        let parsed = remote::validate_modpack_download_url(&url)?;
        let host = parsed.host_str().unwrap_or_default();
        let (digest, len, allowed) = match &hash {
            ExpectedHash::Sha512(s) => (s, 128, host == "cdn.modrinth.com"),
            ExpectedHash::Sha1(s) => (s, 40, host.ends_with(".forgecdn.net")),
            _ => return Err(invalid("不支持的校验算法")),
        };
        if !allowed
            || !name.to_ascii_lowercase().ends_with(".zip")
            || digest.len() != len
            || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid("资源来源、扩展名或校验值无效"));
        }
        let size = size
            .filter(|n| *n > 0 && *n <= 512 * 1024 * 1024)
            .ok_or_else(|| invalid("文件大小无效或超过 512 MiB"))?;
        Ok(Self {
            name: name.into(),
            url,
            size,
            hash,
        })
    }

    fn matches(&self, h: &FileHashes) -> bool {
        self.size == h.size && self.hash.matches_all(&h.sha1, &h.md5, &h.sha256, &h.sha512)
    }
}

impl<'a> Api<'a> {
    fn new(db: &'a Database, scheduler: &'a DownloadScheduler) -> AppResult<Self> {
        Ok(Self {
            db,
            scheduler,
            client: marketplace::scheduled_client(scheduler)?,
            #[cfg(test)]
            api_base_override: None,
        })
    }

    fn base(&self, source: &str) -> &str {
        #[cfg(test)]
        if let Some(base) = &self.api_base_override {
            return base;
        }
        if source == "modrinth" {
            marketplace::MODRINTH_API
        } else {
            marketplace::CURSEFORGE_API
        }
    }

    fn cf(&self, path: &str) -> AppResult<RequestBuilder> {
        let req = self
            .client
            .get(format!("{}{path}", self.base("curseforge")));
        #[cfg(test)]
        if self.api_base_override.is_some() {
            return Ok(req);
        }
        let key = app_config::get_curseforge_api_key(self.db)?
            .map(|s| marketplace::sanitize_curseforge_key(&s))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("请先配置 CurseForge API Key"))?;
        Ok(req.header("x-api-key", key))
    }

    async fn identify(&self, hashes: &[&str]) -> AppResult<BTreeMap<String, Value>> {
        let mut matches = BTreeMap::new();
        for batch in hashes.chunks(100) {
            let doc = fetch(
                self.client
                    .post(format!("{}/version_files", self.base("modrinth")))
                    .json(&json!({"algorithm":"sha512", "hashes":batch})),
            )
            .await?;
            if !doc.is_object() {
                return Err(invalid("无效 Modrinth 哈希列表"));
            }
            for &sha in batch {
                if let Some(v) = doc.get(sha).filter(|v| mr_match(v, sha)) {
                    matches.insert(sha.into(), v.clone());
                }
            }
        }
        Ok(matches)
    }

    async fn exact(&self, source: &str, project: &str, id: &str) -> AppResult<Value> {
        validate_ids(source, project, id)?;
        let doc = if source == "modrinth" {
            fetch(
                self.client
                    .get(format!("{}/version/{id}", self.base(source))),
            )
            .await?
        } else {
            fetch(self.cf(&format!("/mods/{project}/files/{id}"))?).await?["data"].take()
        };
        if !belongs(&doc, source, project) || version_id(&doc)? != id {
            return Err(invalid("版本与指定项目或文件 ID 不匹配"));
        }
        Ok(doc)
    }

    async fn latest(
        &self,
        source: &str,
        project: &str,
        req: &CheckAssetUpdatesRequest,
    ) -> AppResult<Option<Value>> {
        let mc = req.mc_version.as_deref().unwrap_or_default().trim();
        let channel = req.channel.unwrap_or_default();
        let mut index = 0;
        loop {
            let page = if source == "modrinth" {
                fetch(
                    self.client
                        .get(format!("{}/project/{project}/version", self.base(source))),
                )
                .await?
            } else {
                let mut query = self
                    .cf(&format!("/mods/{project}/files"))?
                    .query(&[("pageSize", 50usize), ("index", index)]);
                if !mc.is_empty() {
                    query = query.query(&[("gameVersion", mc)]);
                }
                fetch(query).await?
            };
            let files = if source == "modrinth" {
                &page
            } else {
                &page["data"]
            };
            let files = files
                .as_array()
                .ok_or_else(|| invalid("无效项目版本列表"))?;
            let latest = files
                .iter()
                .filter(|v| {
                    belongs(v, source, project) && compatible(v, source, req.kind, mc, channel)
                })
                .max_by_key(|v| published(v));
            index += files.len();
            if latest.is_some()
                || source == "modrinth"
                || files.is_empty()
                || index >= 10000
                || index as u64
                    >= page["pagination"]["totalCount"]
                        .as_u64()
                        .unwrap_or_default()
            {
                return Ok(latest.cloned());
            }
        }
    }
}

pub(crate) struct AssetScan {
    req: CheckAssetUpdatesRequest,
    entries: Vec<AssetUpdateEntry>,
    pending: Vec<(usize, FileHashes, Option<TrackedAssetSource>)>,
    warnings: Vec<String>,
}

impl AssetScan {
    pub(crate) fn read(db: &Database, req: CheckAssetUpdatesRequest) -> AppResult<Self> {
        use AssetUpdateStatus::*;
        let scope = Scope::open(db, &req.game_dir, req.kind, req.save_name.as_deref())?;
        let listing = scope.instance.list_assets(
            match req.kind {
                AssetUpdateKind::Shaderpacks => Kind::Shaderpacks,
                AssetUpdateKind::Resourcepacks => Kind::Resourcepacks,
                AssetUpdateKind::Datapacks => Kind::Datapacks,
            },
            req.save_name.as_deref(),
        )?;
        let warnings = listing.warning.into_iter().collect();
        let sources = load_sources(db)?;
        let mut entries = Vec::new();
        let mut pending = Vec::new();
        for asset in listing.items {
            let name = asset.file_name;
            if !asset.is_dir && zip_name(&name).is_none() {
                continue;
            }
            let mut entry = AssetUpdateEntry {
                display_name: if asset.is_dir {
                    name.clone()
                } else {
                    name.strip_suffix(".disabled")
                        .unwrap_or(&name)
                        .rsplit_once('.')
                        .map_or(name.as_str(), |(stem, _)| stem)
                        .to_owned()
                },
                file_name: name.clone(),
                kind: req.kind,
                save_name: req.save_name.clone(),
                status: Untracked,
                current_sha256: String::new(),
                source: None,
                project_id: None,
                current_version: None,
                latest_version: None,
                latest_version_id: None,
                latest_file_name: None,
                file_size: None,
                changelog_preview: None,
                can_auto_update: false,
                requires_world_backup: req.kind == AssetUpdateKind::Datapacks
                    && req.save_name.is_some(),
                reason: Some(UNKNOWN.into()),
            };
            if asset.is_dir {
                entry.status = UnsupportedDir;
                entry.reason = Some(DIRECTORY.into());
            } else {
                let path = safe_join(&scope.dir, &name)?;
                regular(&path)?;
                let hashes = compute_file_hashes(&path)?;
                entry.current_sha256.clone_from(&hashes.sha256);
                let record = tracked(&sources, &scope.dir, &name);
                if let Some(r) = record {
                    entry.source = Some(r.source.clone());
                    entry.project_id = Some(r.project_id.clone());
                    entry.current_version = Some(r.version_id.clone());
                }
                if record.is_some_and(|r| !r.matches(&hashes, req.kind)) {
                    entry.status = LocallyModified;
                    entry.reason = Some(MODIFIED.into());
                } else {
                    pending.push((entries.len(), hashes, record.cloned()));
                }
            }
            entries.push(entry);
        }
        Ok(Self {
            req,
            entries,
            pending,
            warnings,
        })
    }

    pub(crate) async fn check(
        self,
        db: &Database,
        scheduler: &DownloadScheduler,
    ) -> AppResult<AssetUpdateCheckReport> {
        Api::new(db, scheduler)?.resolve(self).await
    }
}

impl Api<'_> {
    #[cfg(test)]
    async fn check(&self, req: CheckAssetUpdatesRequest) -> AppResult<AssetUpdateCheckReport> {
        self.resolve(AssetScan::read(self.db, req)?).await
    }

    async fn resolve(&self, scan: AssetScan) -> AppResult<AssetUpdateCheckReport> {
        use AssetUpdateStatus::*;
        let AssetScan {
            req,
            mut entries,
            pending,
            mut warnings,
        } = scan;
        let unknown: Vec<_> = pending
            .iter()
            .filter(|(_, _, r)| r.is_none())
            .map(|(_, h, _)| h.sha512.as_str())
            .collect();
        let identified = match self.identify(&unknown).await {
            Ok(matches) => matches,
            Err(e) => {
                warnings.push(format!("Modrinth 哈希查询失败：{e}"));
                BTreeMap::new()
            }
        };
        for (index, h, record) in pending {
            let entry = &mut entries[index];
            if let Err(e) = self
                .inspect_update(&req, entry, &h, record.as_ref(), identified.get(&h.sha512))
                .await
            {
                let reason = format!("未能验证上游版本：{e}");
                warnings.push(format!("{}：{reason}", entry.file_name));
                entry.reason = Some(reason);
            }
        }
        let count = |status| entries.iter().filter(|e| e.status == status).count();
        Ok(AssetUpdateCheckReport {
            checked_at: Utc::now().to_rfc3339(),
            game_dir: req.game_dir,
            kind: req.kind,
            save_name: req.save_name,
            mc_version: req.mc_version,
            update_available_count: count(UpdateAvailable),
            locally_modified_count: count(LocallyModified),
            untracked_count: count(Untracked),
            entries,
            warnings,
        })
    }

    async fn inspect_update(
        &self,
        req: &CheckAssetUpdatesRequest,
        entry: &mut AssetUpdateEntry,
        h: &FileHashes,
        record: Option<&TrackedAssetSource>,
        identified: Option<&Value>,
    ) -> AppResult<()> {
        let current;
        let (source, project, old) = if let Some(r) = record {
            current = self.exact(&r.source, &r.project_id, &r.version_id).await?;
            (r.source.as_str(), r.project_id.as_str(), &current)
        } else if let Some(doc) = identified {
            let pid = required(doc, "project_id")?;
            validate_ids("modrinth", pid, required(doc, "id")?)?;
            ("modrinth", pid, doc)
        } else {
            return Ok(());
        };
        entry.source = Some(source.into());
        entry.project_id = Some(project.into());
        entry.current_version = Some(label(old)?.into());
        if let Some(doc) = self.latest(source, project, req).await? {
            if newer(old, &doc)? {
                let id = version_id(&doc)?;
                validate_ids(source, project, &id)?;
                let target = Target::parse(&doc, source)?;
                if !target.matches(h) {
                    entry.latest_version = Some(label(&doc)?.into());
                    entry.latest_version_id = Some(id);
                    entry.latest_file_name = Some(target.name);
                    entry.file_size = Some(target.size);
                    entry.changelog_preview = doc["changelog"]
                        .as_str()
                        .map(|s| s.chars().take(180).collect());
                    entry.status = AssetUpdateStatus::UpdateAvailable;
                    entry.can_auto_update = req.kind != AssetUpdateKind::Datapacks;
                    entry.reason = match (entry.can_auto_update, entry.requires_world_backup) {
                        (true, _) => None,
                        (_, true) => Some("更新数据包需要确认并先备份存档".into()),
                        _ => Some("全局数据包更新需要手动确认".into()),
                    };
                    return Ok(());
                }
            }
        }
        entry.status = AssetUpdateStatus::UpToDate;
        entry.reason = None;
        Ok(())
    }
}

pub async fn apply_instance_asset_updates(
    db: &Database,
    scheduler: &DownloadScheduler,
    running: &RunningGameRegistry,
    request: ApplyAssetUpdatesRequest,
) -> AppResult<ApplyAssetUpdatesResult> {
    Api::new(db, scheduler)?.apply(running, request).await
}

struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("tmp.part"));
        let _ = fs::remove_file(self.0.with_extension("tmp.part.meta"));
    }
}

impl Api<'_> {
    async fn apply(
        &self,
        running: &RunningGameRegistry,
        req: ApplyAssetUpdatesRequest,
    ) -> AppResult<ApplyAssetUpdatesResult> {
        let scope = Scope::open(self.db, &req.game_dir, req.kind, req.save_name.as_deref())?;
        scope.ensure_stopped(running)?;
        let mut result = ApplyAssetUpdatesResult::default();
        if let Some(save) = &req.save_name {
            if !req.backup_world_first {
                return Err(invalid("更新存档数据包前必须先备份存档"));
            }
            if !req.items.is_empty() {
                result.world_backup_file = Some(scope.instance.backup(save)?.file_name);
            }
        }
        for item in req.items {
            let outcome = self
                .apply_one(&scope, running, &item)
                .await
                .unwrap_or_else(|e| AssetUpdateOutcomeItem {
                    file_name: item.file_name,
                    new_file_name: None,
                    status: "failed".into(),
                    message: e.to_string(),
                });
            match outcome.status.as_str() {
                "updated" => result.updated_count += 1,
                "failed" => result.failed_count += 1,
                _ => result.skipped_count += 1,
            }
            result.items.push(outcome);
        }
        Ok(result)
    }

    async fn apply_one(
        &self,
        scope: &Scope,
        running: &RunningGameRegistry,
        item: &ApplyAssetUpdateItem,
    ) -> AppResult<AssetUpdateOutcomeItem> {
        let outcome = |status: &str, message: &str, new_file_name| AssetUpdateOutcomeItem {
            file_name: item.file_name.clone(),
            new_file_name,
            status: status.into(),
            message: message.into(),
        };
        let modified = || outcome("skipped_modified", MODIFIED, None);
        let unknown = || outcome("skipped_untracked", UNKNOWN, None);
        let name = &item.file_name;
        sanitize_single_filename(name)?;
        let base = zip_name(name).ok_or_else(|| invalid("仅支持 ZIP 文件"))?;
        scope.check_dir()?;
        let path = safe_join(&scope.dir, name)?;
        regular(&path)?;
        let local = compute_file_hashes(&path)?;
        let sources = load_sources(self.db)?;
        let record = tracked(&sources, &scope.dir, name);
        if !local
            .sha256
            .eq_ignore_ascii_case(&item.expected_current_sha256)
            || record.is_some_and(|r| !r.matches(&local, scope.kind))
        {
            return Ok(modified());
        }
        let source = item.source.as_str();
        let pid = item.project_id.as_str();
        let old = if let Some(r) = record {
            if r.source != source || r.project_id != pid {
                return Ok(unknown());
            }
            self.exact(source, pid, &r.version_id).await?
        } else {
            if source != "modrinth" {
                return Ok(unknown());
            }
            let Some(doc) = self.identify(&[&local.sha512]).await?.remove(&local.sha512) else {
                return Ok(unknown());
            };
            if !belongs(&doc, source, pid) {
                return Ok(unknown());
            }
            doc
        };
        let doc = self.exact(source, pid, &item.target_version_id).await?;
        if !compatible(&doc, source, scope.kind, "", AssetUpdateChannel::Alpha)
            || !newer(&old, &doc)?
        {
            return Err(invalid("目标版本不适用或不是较新版本"));
        }
        let target = Target::parse(&doc, source)?;
        if target.matches(&local) {
            return Err(invalid("目标版本与本地内容相同"));
        }
        let new_name = if base != name {
            format!("{}.disabled", target.name)
        } else {
            target.name.clone()
        };
        scope.check_dir()?;
        scope.ensure_stopped(running)?;
        let dest = safe_join(&scope.dir, &new_name)?;
        if dest != path && dest.try_exists()? {
            return Err(invalid("目标文件已存在，拒绝覆盖"));
        }
        let stage = Stage(
            scope
                .dir
                .join(format!(".asset-{}.tmp", uuid::Uuid::new_v4())),
        );
        let url = target.url.clone();
        #[cfg(test)]
        let url = self
            .api_base_override
            .as_ref()
            .map(|base| format!("{base}/download"))
            .unwrap_or(url);
        let request = DownloadRequest {
            id: uuid::Uuid::new_v4().to_string(),
            url,
            dest_path: stage.0.clone(),
            expected_size: Some(target.size),
            expected_hash: Some(target.hash.clone()),
            verify_zip: true,
            label: new_name.clone(),
            ..Default::default()
        };
        let client =
            remote::scoped_client(self.scheduler, reqwest::redirect::Policy::none(), false)?;
        #[cfg(test)]
        let client = if self.api_base_override.is_some() {
            self.client.clone()
        } else {
            client
        };
        let id = request.id.clone();
        if let Err(error) = self
            .scheduler
            .download(&client, request, &AtomicBool::new(false))
            .await
        {
            // Generic retries would write to a discarded stage without the backup/commit guards.
            self.scheduler
                .failed_queue()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(error.into());
        }
        scope.check_dir()?;
        let staged = regular(&stage.0)?;
        let downloaded = compute_file_hashes(&stage.0)?;
        if !target.matches(&downloaded) {
            return Err(AppError::HashMismatch("暂存文件校验失败".into()));
        }
        let before = regular(&path)?;
        if compute_file_hashes(&path)? != local {
            return Ok(modified());
        }
        let next = TrackedAssetSource {
            source: source.into(),
            project_id: pid.into(),
            version_id: item.target_version_id.clone(),
            file_name: new_name.clone(),
            installed_sha256: downloaded.sha256,
            installed_sha512: downloaded.sha512,
            kind: scope.kind,
            recorded_at: Utc::now().to_rfc3339(),
        };
        let stored = store_source(self.db, &dest, next, Some((name, record)), || {
            scope.check_dir()?;
            scope.ensure_stopped(running)?;
            let current = regular(&path)?;
            if current.len() != local.size || current.modified()? != before.modified()? {
                return Err(AppError::HashMismatch(MODIFIED.into()));
            }
            let ready = regular(&stage.0)?;
            if ready.len() != target.size || ready.modified()? != staged.modified()? {
                return Err(invalid("暂存文件发生变化"));
            }
            if path == dest {
                fs::rename(&stage.0, &dest)?;
            } else {
                // Atomic no-clobber publication. A racing destination must never be replaced.
                fs::hard_link(&stage.0, &dest)?;
                if let Err(e) = fs::remove_file(&path) {
                    let _ = fs::remove_file(&dest);
                    return Err(e.into());
                }
            }
            Ok(())
        });
        match stored {
            Err(AppError::Conflict(_)) => return Ok(unknown()),
            Err(AppError::HashMismatch(_)) => return Ok(modified()),
            other => other?,
        }
        Ok(outcome("updated", "资源已更新", Some(new_name)))
    }
}

#[cfg(test)]
mod tests {
    use super::AssetUpdateKind::*;
    use super::*;
    use crate::core::download_scheduler::{DownloadPolicy, ProxyMode};
    use sha2::{Digest, Sha512};
    use std::{
        io::{BufRead, BufReader, Cursor, Read, Write},
        net::{TcpListener, TcpStream},
        thread,
    };
    use tauri::async_runtime::block_on;

    fn archive(payload: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(payload.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    struct Server {
        base: String,
        worker: Option<thread::JoinHandle<()>>,
    }

    impl Server {
        fn new(handler: impl Fn(&str, &[u8]) -> Vec<u8> + Send + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let worker = thread::spawn(move || {
                for stream in listener.incoming() {
                    let mut stream = stream.unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 {
                        break;
                    }
                    let path = line
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                        .split('?')
                        .next()
                        .unwrap()
                        .to_owned();
                    let mut size = 0;
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                            break;
                        }
                        if let Some(s) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            size = s.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; size];
                    reader.read_exact(&mut body).unwrap();
                    let data = handler(&path, &body);
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                        data.len()
                    )
                    .unwrap();
                    stream.write_all(&data).unwrap();
                }
            });
            Self {
                base,
                worker: Some(worker),
            }
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = TcpStream::connect(self.base.trim_start_matches("http://"));
            let result = self.worker.take().unwrap().join();
            if !thread::panicking() {
                result.unwrap();
            }
        }
    }

    struct Fixture {
        db: Database,
        scheduler: DownloadScheduler,
        running: RunningGameRegistry,
        check: CheckAssetUpdatesRequest,
        file: PathBuf,
        _root: tempfile::TempDir,
    }

    impl Fixture {
        fn new(kind: AssetUpdateKind, world: bool, name: &str) -> Self {
            let root = tempfile::tempdir().unwrap();
            let db = Database::open(&root.path().join("db.sqlite")).unwrap();
            let game = root.path().join("game");
            let dir = game.join(match kind {
                Shaderpacks => "shaderpacks",
                Resourcepacks => "resourcepacks",
                Datapacks if world => "saves/Test/datapacks",
                Datapacks => "datapacks",
            });
            fs::create_dir_all(&dir).unwrap();
            if world {
                fs::write(game.join("saves/Test/level.dat"), b"world").unwrap();
            }
            let file = dir.join(name);
            fs::write(&file, archive("old")).unwrap();
            let game_dir = game.to_str().unwrap().to_owned();
            db.upsert_game_root("root", &game_dir, "custom", false)
                .unwrap();
            let check = CheckAssetUpdatesRequest {
                game_dir,
                kind,
                save_name: world.then(|| "Test".into()),
                mc_version: Some("1.21".into()),
                channel: None,
            };
            let scheduler = DownloadScheduler::new(DownloadPolicy {
                proxy_mode: ProxyMode::Direct,
                max_retries: 0,
                ..Default::default()
            })
            .with_allow_http_loopback(true);
            Self {
                db,
                scheduler,
                running: RunningGameRegistry::default(),
                check,
                file,
                _root: root,
            }
        }
        fn track(&self) {
            record_installed_asset_source(
                &self.db,
                &self.file,
                self.check.kind,
                "modrinth",
                "project",
                "old",
            )
            .unwrap();
        }
        fn request(&self) -> ApplyAssetUpdatesRequest {
            ApplyAssetUpdatesRequest {
                game_dir: self.check.game_dir.clone(),
                kind: self.check.kind,
                save_name: self.check.save_name.clone(),
                items: vec![ApplyAssetUpdateItem {
                    file_name: self.file.file_name().unwrap().to_str().unwrap().into(),
                    expected_current_sha256: compute_file_hashes(&self.file).unwrap().sha256,
                    source: "modrinth".into(),
                    project_id: "project".into(),
                    target_version_id: "new".into(),
                }],
                backup_world_first: true,
            }
        }
        fn api(&self, server: &Server) -> Api<'_> {
            let mut api = Api::new(&self.db, &self.scheduler).unwrap();
            api.api_base_override = Some(server.base.clone());
            api
        }
        fn server(
            &self,
            name: &str,
            expected: &[u8],
            download: impl Fn() -> Vec<u8> + Send + 'static,
        ) -> Server {
            let sha = compute_file_hashes(&self.file).unwrap().sha512;
            let old = json!({"id":"old","project_id":"project","version_number":"1.0.0",
                "date_published":"2025-01-01T00:00:00Z","files":[{"filename":"pack.zip","hashes":{"sha512":sha}}]});
            let new = json!({"id":"new","project_id":"project","version_number":"2.0.0",
                "date_published":"2025-02-01T00:00:00Z","version_type":"release","game_versions":["1.21"],
                "loaders":[match self.check.kind {Shaderpacks=>"iris",Resourcepacks=>"minecraft",Datapacks=>"datapack"}],
                "files":[{"primary":true,"filename":name,"url":"https://cdn.modrinth.com/file.zip",
                "size":expected.len(),"hashes":{"sha512":hex::encode(Sha512::digest(expected))}}]});
            let mut beta = new.clone();
            beta["version_type"] = json!("beta");
            beta["id"] = json!("preview");
            beta["date_published"] = json!("2025-03-01T00:00:00Z");
            Server::new(move |path, body| match path {
                "/version_files" => {
                    assert_eq!(
                        serde_json::from_slice::<Value>(body).unwrap(),
                        json!({"algorithm":"sha512","hashes":[sha]})
                    );
                    json!({(sha.clone()):old}).to_string().into_bytes()
                }
                "/version/old" => old.to_string().into_bytes(),
                "/version/new" => new.to_string().into_bytes(),
                "/project/project/version" => json!([beta, new]).to_string().into_bytes(),
                "/download" => download(),
                _ => panic!("unexpected request {path}"),
            })
        }
    }

    #[test]
    fn ipc_defaults_and_channel_filters() {
        let request: ApplyAssetUpdatesRequest = serde_json::from_value(json!({
            "gameDir": "game", "kind": "datapacks", "saveName": "Test", "items": []
        }))
        .unwrap();
        assert!(request.backup_world_first);
        assert_eq!(
            serde_json::to_value(AssetUpdateStatus::LocallyModified).unwrap(),
            "locally_modified"
        );
        let preview = json!({"version_type":"beta","loaders":["iris"],"game_versions":["1.21"]});
        assert!(!compatible(
            &preview,
            "modrinth",
            Shaderpacks,
            "1.21",
            Default::default()
        ));
        assert!(compatible(
            &preview,
            "modrinth",
            Shaderpacks,
            "1.21",
            AssetUpdateChannel::Beta
        ));
        assert!(!compatible(
            &preview,
            "modrinth",
            Datapacks,
            "1.21",
            AssetUpdateChannel::Alpha
        ));
        assert!(!compatible(
            &preview,
            "modrinth",
            Shaderpacks,
            "1.20",
            AssetUpdateChannel::Alpha
        ));
    }

    #[test]
    fn download_metadata_is_bound_to_the_platform() {
        let mut doc = json!({"files":[{
            "url":"https://edge.forgecdn.net/pack.zip","filename":"pack.zip",
            "size":50,"hashes":{"sha512":"a".repeat(128)}
        }]});
        assert!(Target::parse(&doc, "modrinth").is_err());
        doc["files"][0]["url"] = json!("https://cdn.modrinth.com/pack.zip");
        assert!(Target::parse(&doc, "modrinth").is_ok());
        for name in ["../pack.zip", "pack.jar", "pack.zip.disabled", "NUL.zip"] {
            doc["files"][0]["filename"] = json!(name);
            assert!(Target::parse(&doc, "modrinth").is_err());
        }
    }

    #[test]
    fn tracked_zip_same_name_and_disabled_rename() {
        for (kind, name, target, installed) in [
            (Shaderpacks, "pack.zip", "pack.zip", "pack.zip"),
            (
                Resourcepacks,
                "pack.zip.disabled",
                "next.zip",
                "next.zip.disabled",
            ),
        ] {
            let f = Fixture::new(kind, false, name);
            f.track();
            let bytes = archive("new");
            let server = f.server(target, &bytes, {
                let data = bytes.clone();
                move || data.clone()
            });
            let api = f.api(&server);
            let report = block_on(api.check(f.check.clone())).unwrap();
            assert_eq!(report.update_available_count, 1, "{report:?}");
            let entry = &report.entries[0];
            assert!(entry.can_auto_update);
            assert_eq!(entry.latest_version_id.as_deref(), Some("new"));
            let result = block_on(api.apply(&f.running, f.request())).unwrap();
            assert_eq!(result.updated_count, 1, "{result:?}");
            let dest = f.file.with_file_name(installed);
            assert_eq!(fs::read(&dest).unwrap(), bytes);
            if name != installed {
                assert!(!f.file.exists());
            }
            let all = load_sources(&f.db).unwrap();
            assert_eq!(all.len(), 1);
            let r = &all[&asset_key(dest.parent().unwrap(), installed)];
            assert_eq!(r.version_id, "new");
            assert!(r.matches(&compute_file_hashes(&dest).unwrap(), kind));
        }
    }

    #[test]
    fn local_changes_are_protected_even_if_caller_supplies_the_new_hash() {
        let f = Fixture::new(Resourcepacks, false, "pack.zip");
        f.track();
        fs::write(&f.file, b"local").unwrap();
        let server = Server::new(|_, _| panic!("modified files must not trigger HTTP"));
        let api = f.api(&server);
        let report = block_on(api.check(f.check.clone())).unwrap();
        assert_eq!(report.locally_modified_count, 1);
        assert_eq!(report.entries[0].status, AssetUpdateStatus::LocallyModified);
        assert!(!report.entries[0].can_auto_update);
        let result = block_on(api.apply(&f.running, f.request())).unwrap();
        assert_eq!(result.items[0].status, "skipped_modified");
        assert_eq!(fs::read(&f.file).unwrap(), b"local");
    }

    #[test]
    fn untracked_files_require_a_matching_upstream_digest() {
        let f = Fixture::new(Shaderpacks, false, "pack.zip");
        let original = fs::read(&f.file).unwrap();
        let server = Server::new(|path, _| {
            assert_eq!(path, "/version_files");
            b"{}".to_vec()
        });
        let api = f.api(&server);
        let report = block_on(api.check(f.check.clone())).unwrap();
        assert_eq!(report.untracked_count, 1);
        assert_eq!(report.entries[0].status, AssetUpdateStatus::Untracked);
        assert!(!report.entries[0].can_auto_update);
        let result = block_on(api.apply(&f.running, f.request())).unwrap();
        assert_eq!(result.items[0].status, "skipped_untracked");
        assert_eq!(fs::read(&f.file).unwrap(), original);
    }

    #[test]
    fn verified_global_datapack_needs_confirmation_but_no_world_backup() {
        let f = Fixture::new(Datapacks, false, "pack.zip");
        let data = archive("new");
        let server = f.server("pack.zip", &data, {
            let bytes = data.clone();
            move || bytes.clone()
        });
        let api = f.api(&server);
        let report = block_on(api.check(f.check.clone())).unwrap();
        let entry = &report.entries[0];
        assert_eq!(entry.status, AssetUpdateStatus::UpdateAvailable);
        assert!(!entry.can_auto_update && !entry.requires_world_backup);
        let result = block_on(api.apply(&f.running, f.request())).unwrap();
        assert_eq!(result.updated_count, 1, "{result:?}");
        assert!(result.world_backup_file.is_none());
    }

    #[test]
    fn world_is_backed_up_before_download_and_backup_failure_aborts() {
        let f = Fixture::new(Datapacks, true, "pack.zip");
        f.track();
        let original = fs::read(&f.file).unwrap();
        let backups = Path::new(&f.check.game_dir).join("craftshelf_backups/saves");
        let dir = backups.clone();
        let data = archive("new");
        let server = f.server("pack.zip", &data, {
            let bytes = data.clone();
            move || {
                assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
                bytes.clone()
            }
        });
        let api = f.api(&server);
        let report = block_on(api.check(f.check.clone())).unwrap();
        let entry = &report.entries[0];
        assert_eq!(entry.status, AssetUpdateStatus::UpdateAvailable);
        assert!(entry.requires_world_backup && !entry.can_auto_update);
        let mut req = f.request();
        req.backup_world_first = false;
        assert!(matches!(
            block_on(api.apply(&f.running, req)),
            Err(AppError::InvalidInput(_))
        ));
        assert!(!backups.exists());
        let blocker = backups.parent().unwrap();
        fs::write(blocker, b"blocked").unwrap();
        assert!(block_on(api.apply(&f.running, f.request())).is_err());
        assert_eq!(fs::read(&f.file).unwrap(), original);
        fs::remove_file(blocker).unwrap();
        let result = block_on(api.apply(&f.running, f.request())).unwrap();
        assert_eq!(result.updated_count, 1, "{result:?}");
        let file = fs::File::open(backups.join(result.world_backup_file.unwrap())).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        let mut saved = vec![];
        zip.by_name("datapacks/pack.zip")
            .unwrap()
            .read_to_end(&mut saved)
            .unwrap();
        assert_eq!(saved, original);
        assert_eq!(fs::read(&f.file).unwrap(), data);
    }

    #[test]
    fn directory_and_unregistered_root_are_refused() {
        let f = Fixture::new(Resourcepacks, false, "pack.zip");
        let mut req = f.request();
        fs::remove_file(&f.file).unwrap();
        fs::create_dir(&f.file).unwrap();
        fs::write(f.file.join("marker"), b"keep").unwrap();
        let server = Server::new(|_, _| panic!("unexpected HTTP"));
        let api = f.api(&server);
        let report = block_on(api.check(f.check.clone())).unwrap();
        assert_eq!(report.entries[0].status, AssetUpdateStatus::UnsupportedDir);
        assert!(!report.entries[0].can_auto_update);
        assert_eq!(
            block_on(api.apply(&f.running, req.clone()))
                .unwrap()
                .failed_count,
            1
        );
        assert_eq!(fs::read(f.file.join("marker")).unwrap(), b"keep");
        let other = tempfile::tempdir().unwrap();
        req.game_dir = other.path().to_str().unwrap().into();
        let mut check = f.check.clone();
        check.game_dir.clone_from(&req.game_dir);
        assert!(block_on(api.check(check)).is_err());
        assert!(block_on(api.apply(&f.running, req)).is_err());
    }

    #[test]
    fn hash_mismatch_invalid_zip_and_concurrent_edits_keep_original() {
        let f = Fixture::new(Shaderpacks, false, "pack.zip");
        f.track();
        let original = fs::read(&f.file).unwrap();
        let good = archive("new");
        let wrong = vec![0; good.len()];
        for expected in [&good, &wrong] {
            let bad = wrong.clone();
            let server = f.server("pack.zip", expected, move || bad.clone());
            let result = block_on(f.api(&server).apply(&f.running, f.request())).unwrap();
            assert_eq!(result.failed_count, 1, "{result:?}");
            assert_eq!(fs::read(&f.file).unwrap(), original);
            assert_eq!(fs::read_dir(f.file.parent().unwrap()).unwrap().count(), 1);
        }
        let path = f.file.clone();
        let server = f.server("pack.zip", &good, {
            let data = good.clone();
            move || {
                fs::write(&path, b"user edit").unwrap();
                data.clone()
            }
        });
        let result = block_on(f.api(&server).apply(&f.running, f.request())).unwrap();
        assert_eq!(result.items[0].status, "skipped_modified");
        assert_eq!(fs::read(&f.file).unwrap(), b"user edit");
    }

    #[test]
    fn wrong_project_and_existing_destination_do_not_overwrite() {
        let f = Fixture::new(Shaderpacks, false, "pack.zip");
        f.track();
        let original = fs::read(&f.file).unwrap();
        let other = f.file.with_file_name("other.zip");
        fs::write(&other, b"keep").unwrap();
        let server = f.server("other.zip", &archive("new"), || {
            panic!("destination exists")
        });
        let api = f.api(&server);
        let mut req = f.request();
        req.items[0].project_id = "spoof".into();
        assert_eq!(
            block_on(api.apply(&f.running, req)).unwrap().items[0].status,
            "skipped_untracked"
        );
        assert_eq!(
            block_on(api.apply(&f.running, f.request()))
                .unwrap()
                .failed_count,
            1
        );
        assert_eq!(fs::read(&other).unwrap(), b"keep");
        assert_eq!(fs::read(&f.file).unwrap(), original);
    }

    #[test]
    fn curseforge_tracked_zip_uses_exact_file_and_sha1() {
        let f = Fixture::new(Resourcepacks, false, "pack.zip");
        record_installed_asset_source(&f.db, &f.file, Resourcepacks, "curseforge", "42", "1")
            .unwrap();
        let tmp = f._root.path().join("new.zip");
        let bytes = archive("new");
        fs::write(&tmp, &bytes).unwrap();
        let sha = compute_file_hashes(&tmp).unwrap().sha1;
        let old =
            json!({"modId":42,"id":1,"displayName":"1.0.0","fileDate":"2025-01-01T00:00:00Z"});
        let new = json!({"modId":42,"id":2,"displayName":"2.0.0","fileDate":"2025-02-01T00:00:00Z",
            "gameVersions":["1.21"],"fileName":"pack.zip","releaseType":1,"fileLength":bytes.len(),
            "downloadUrl":"https://edge.forgecdn.net/pack.zip","hashes":[{"algo":1,"value":sha}]});
        let data = bytes.clone();
        let server = Server::new(move |path, _| match path {
            "/mods/42/files/1" => json!({"data":old}).to_string().into_bytes(),
            "/mods/42/files/2" => json!({"data":new}).to_string().into_bytes(),
            "/mods/42/files" => json!({"data":[new]}).to_string().into_bytes(),
            "/download" => data.clone(),
            _ => panic!("unexpected path {path}"),
        });
        let api = f.api(&server);
        let report = block_on(api.check(f.check.clone())).unwrap();
        assert_eq!(report.update_available_count, 1, "{report:?}");
        let mut req = f.request();
        req.items[0].source = "curseforge".into();
        req.items[0].project_id = "42".into();
        req.items[0].target_version_id = "2".into();
        let result = block_on(api.apply(&f.running, req)).unwrap();
        assert_eq!(result.updated_count, 1, "{result:?}");
        assert_eq!(fs::read(&f.file).unwrap(), bytes);
    }
}
