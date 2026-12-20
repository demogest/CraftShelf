use super::{
    app_config, marketplace, mod_parser,
    modpack::remote::{self, DownloadJob, DownloadVerifySpec},
    snapshots,
};
use crate::models::{PresetModItem, PresetSummary};
use rayon::prelude::*;
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::{
    modpack::hash::{compute_file_hashes, FileHashes},
    storage::CasStorage,
};
use crate::{
    db::Database,
    error::{AppError, AppResult},
};
use serde::{Deserialize, Serialize};

fn cached_hashes(db: &Database, cas: &CasStorage, hash: &str, size: u64) -> AppResult<FileHashes> {
    if let Some(h) = db.get_mod_hashes(hash)?.filter(|h| h.size == size) {
        return Ok(h);
    }
    let h = compute_file_hashes(&cas.verify_blob(hash)?)?;
    if h.sha256 != hash || h.size != size {
        return Err(AppError::Other("仓库文件与索引不一致".into()));
    }
    db.upsert_mod_hashes(&h)?;
    Ok(h)
}

#[derive(Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Release,
    Beta,
    Alpha,
}
impl Channel {
    fn allows(self, kind: &str) -> bool {
        match kind {
            "release" => true,
            "beta" => self != Self::Release,
            "alpha" => self == Self::Alpha,
            _ => false,
        }
    }
}

fn newer(old: &str, new: &str, old_date: &str, new_date: &str) -> bool {
    let date = |s: &str| chrono::DateTime::parse_from_rfc3339(s).ok();
    let published = date(old_date).zip(date(new_date)).map(|(a, b)| b > a);
    if published == Some(false) {
        return false;
    }
    let clean = |v: &str| semver::Version::parse(v.trim().trim_start_matches('v')).ok();
    if let (Some(a), Some(b)) = (clean(old), clean(new)) {
        return b.cmp_precedence(&a).is_gt();
    }
    if old.trim().eq_ignore_ascii_case(new.trim()) {
        return false;
    }
    let natural = |v: &str| {
        let numbers = |s: &str| {
            s.split(|c: char| !c.is_ascii_digit())
                .filter_map(|n| n.parse::<u64>().ok())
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
    let (a, b) = (natural(old), natural(new));
    if !a.0.is_empty() && !b.0.is_empty() && a != b {
        return b > a;
    }
    published == Some(true)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    mod_hash: String,
    mod_name: String,
    current_version: String,
    latest_version: String,
    source: &'static str,
    project_id: String,
    version_id: String,
    latest_file_name: String,
    file_size: u64,
    channel: Channel,
    changelog_preview: Option<String>,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    spec: DownloadVerifySpec,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PresetUpdateCheckResult {
    updates: Vec<Update>,
    skipped_mods: Vec<String>,
    warnings: Vec<String>,
    checked_count: usize,
    modrinth_checked: usize,
    curseforge_checked: usize,
}

// Missing match -> fallback, matched with no update -> done, API error -> warn and fallback.
type Batch = AppResult<Vec<Option<AppResult<Option<Update>>>>>;
fn route_batch<T: Copy>(
    platform: &str,
    items: &[T],
    result: Batch,
    report: &mut PresetUpdateCheckResult,
    misses: &mut Vec<T>,
) {
    let matches = match result {
        Err(e) => {
            report
                .warnings
                .push(format!("{platform} 查询失败（{} 项）：{e}", items.len()));
            misses.extend_from_slice(items);
            return;
        }
        Ok(rows) => rows,
    };
    for (item, row) in items.iter().zip(matches) {
        match row {
            Some(Ok(update)) => {
                report.checked_count += 1;
                report.updates.extend(update);
            }
            Some(Err(e)) => {
                report
                    .warnings
                    .push(format!("{platform} 查询失败（1 项）：{e}"));
                misses.push(*item);
            }
            None => misses.push(*item),
        }
    }
}

const MR: &str = "https://api.modrinth.com/v2";
const CF: &str = "https://api.curseforge.com/v1";

struct Local<'a> {
    item: &'a PresetModItem,
    hashes: FileHashes,
    loader: &'a str,
}
struct Lookup<'a> {
    db: &'a Database,
    storage: &'a CasStorage,
    client: Client,
    mc: &'a str,
    channel: Channel,
}

fn required<'a>(doc: &'a Value, key: &str) -> AppResult<&'a str> {
    doc[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other(format!("平台缺少 {key}")))
}
async fn fetch(req: RequestBuilder) -> AppResult<Value> {
    req.send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(marketplace::network_error)?
        .json()
        .await
        .map_err(marketplace::network_error)
}
fn contains(list: &Value, want: &str) -> bool {
    list.as_array().is_some_and(|arr| {
        arr.iter()
            .any(|s| s.as_str().is_some_and(|v| v.eq_ignore_ascii_case(want)))
    })
}
fn mr_compatible(doc: &Value, loader: &str, mc: &str, channel: Channel) -> bool {
    contains(&doc["loaders"], loader)
        && (mc.is_empty() || contains(&doc["game_versions"], mc))
        && doc["version_type"]
            .as_str()
            .is_some_and(|v| channel.allows(v))
}
fn validate_update(update: Update) -> AppResult<Option<Update>> {
    marketplace::validate_filename(&update.latest_file_name)?;
    let url = remote::validate_modpack_download_url(&update.url)?;
    let source_ok = match update.source {
        "modrinth" => {
            url.host_str() == Some("cdn.modrinth.com")
                && update.spec.sha512.as_ref().is_some_and(|v| v.len() == 128)
        }
        "curseforge" => {
            url.host_str().is_some_and(|v| v.ends_with(".forgecdn.net"))
                && update.spec.sha1.as_ref().is_some_and(|v| v.len() == 40)
        }
        _ => false,
    };
    if !source_ok
        || update.file_size == 0
        || !update
            .latest_file_name
            .to_ascii_lowercase()
            .ends_with(".jar")
    {
        return Err(AppError::Other("更新文件来源、大小或校验值无效".into()));
    }
    Ok(Some(update))
}

impl Lookup<'_> {
    fn remember(&self, local: &Local<'_>, source: &str, pid: &str, version: &str) {
        // GC can remove the original mod while the platform request is in flight.
        let hash = &local.item.mod_hash;
        if let Err(e) = self
            .storage
            .begin_write()
            .and_then(|_guard| self.db.upsert_mod_source(hash, source, pid, version))
        {
            eprintln!("记录模组来源失败 ({source}/{pid}, {hash})：{e}");
        }
    }

    async fn mr_batch(&self, batch: &[&Local<'_>]) -> Batch {
        let loader = batch[0].loader;
        let hashes: Vec<_> = batch.iter().map(|l| &l.hashes.sha512).collect();
        let versions: Vec<_> = (!self.mc.is_empty())
            .then_some(self.mc)
            .into_iter()
            .collect();
        let latest = fetch(
            self.client
                .post(format!("{MR}/version_files/update"))
                .json(&json!({
                "hashes":hashes,"algorithm":"sha512","loaders":[loader],"game_versions":versions
                })),
        )
        .await?;
        if !latest.is_object() {
            return Err(AppError::Other("无效更新列表".into()));
        }
        if latest.as_object().is_some_and(|m| m.is_empty()) {
            return Ok(batch.iter().map(|_| None).collect());
        }
        // Use the exact installed release for provenance, time and version comparison.
        let installed = fetch(
            self.client
                .post(format!("{MR}/version_files"))
                .json(&json!({"hashes":hashes,"algorithm":"sha512"})),
        )
        .await?;
        if !installed.is_object() {
            return Err(AppError::Other("无效版本列表".into()));
        }
        let mut rows = vec![];
        for l in batch {
            let sha = &l.hashes.sha512;
            rows.push(match latest.get(sha) {
                Some(doc) => Some(self.mr_update(l, &installed[sha], doc).await),
                None => None,
            });
        }
        Ok(rows)
    }

    async fn mr_update(
        &self,
        l: &Local<'_>,
        old: &Value,
        latest: &Value,
    ) -> AppResult<Option<Update>> {
        let pid = required(old, "project_id")?;
        if !pid.bytes().all(|b| b.is_ascii_alphanumeric())
            || latest["project_id"] != pid
            || !old["files"].as_array().is_some_and(|files| {
                files
                    .iter()
                    .any(|f| f["hashes"]["sha512"] == l.hashes.sha512)
            })
        {
            return Err(AppError::Other("Modrinth 项目或文件不匹配".into()));
        }
        self.remember(l, "modrinth", pid, required(old, "id")?);
        let versions;
        let doc = if mr_compatible(latest, l.loader, self.mc, self.channel) {
            latest
        } else {
            // The batch endpoint can return a preview even when a newer stable build exists.
            versions = fetch(self.client.get(format!("{MR}/project/{pid}/version"))).await?;
            let Some(v) = versions
                .as_array()
                .ok_or_else(|| AppError::Other("无效项目版本列表".into()))?
                .iter()
                .filter(|v| {
                    v["project_id"] == pid && mr_compatible(v, l.loader, self.mc, self.channel)
                })
                .max_by_key(|v| v["date_published"].as_str())
            else {
                return Ok(None);
            };
            v
        };
        let current = required(old, "version_number")?;
        let next = required(doc, "version_number")?;
        if old["id"] == doc["id"]
            || !newer(
                current,
                next,
                required(old, "date_published")?,
                required(doc, "date_published")?,
            )
        {
            return Ok(None);
        }
        let file = doc["files"]
            .as_array()
            .and_then(|files| {
                files
                    .iter()
                    .find(|f| f["primary"] == true)
                    .or_else(|| files.first())
            })
            .ok_or_else(|| AppError::Other("更新缺少主文件".into()))?;
        let sha = required(&file["hashes"], "sha512")?;
        if sha.eq_ignore_ascii_case(&l.hashes.sha512) {
            return Ok(None);
        }
        let size = file["size"].as_u64();
        validate_update(Update {
            mod_hash: l.item.mod_hash.clone(),
            mod_name: l.item.mod_info.name.clone(),
            current_version: current.into(),
            latest_version: next.into(),
            source: "modrinth",
            project_id: pid.into(),
            version_id: required(doc, "id")?.into(),
            latest_file_name: required(file, "filename")?.into(),
            file_size: size.unwrap_or_default(),
            channel: self.channel,
            changelog_preview: doc["changelog"]
                .as_str()
                .map(|s| s.chars().take(180).collect()),
            url: required(file, "url")?.into(),
            spec: DownloadVerifySpec {
                sha512: Some(sha.into()),
                sha1: file["hashes"]["sha1"].as_str().map(str::to_owned),
                md5: None,
                expected_size: size,
                require_zip_magic: true,
            },
        })
    }

    async fn cf_batch(&self, batch: &[&Local<'_>], key: &str) -> Batch {
        let fps: Vec<_> = batch.iter().map(|l| l.hashes.curseforge_murmur2).collect();
        let data = fetch(
            self.client
                .post(format!("{CF}/fingerprints/432"))
                .header("x-api-key", key)
                .json(&json!({"fingerprints":fps})),
        )
        .await?;
        let exact = data["data"]["exactMatches"]
            .as_array()
            .ok_or_else(|| AppError::Other("无效指纹列表".into()))?;
        let mut rows = vec![];
        for l in batch {
            // Murmur2 is a lookup hint only. Require an exact platform checksum and length.
            let matched = exact
                .iter()
                .map(|m| &m["file"])
                .find(|f| cf_matches(f, &l.hashes));
            rows.push(match matched {
                Some(file) => Some(self.cf_update(l, key, file).await),
                None => None,
            });
        }
        Ok(rows)
    }

    async fn cf_update(&self, l: &Local<'_>, key: &str, old: &Value) -> AppResult<Option<Update>> {
        let pid = old["modId"]
            .as_u64()
            .ok_or_else(|| AppError::Other("缺少项目 ID".into()))?;
        let fid = old["id"]
            .as_u64()
            .ok_or_else(|| AppError::Other("缺少文件 ID".into()))?;
        self.remember(l, "curseforge", &pid.to_string(), &fid.to_string());
        let loader = marketplace::curseforge_loader_type(l.loader)
            .ok_or_else(|| AppError::Other("不支持的加载器".into()))?;
        let mut index = 0;
        let file = loop {
            let mut req = self
                .client
                .get(format!("{CF}/mods/{pid}/files"))
                .header("x-api-key", key)
                .query(&[
                    ("modLoaderType", loader),
                    ("pageSize", 50),
                    ("index", index),
                ]);
            if !self.mc.is_empty() {
                req = req.query(&[("gameVersion", self.mc)])
            }
            let page = fetch(req).await?;
            let files = page["data"]
                .as_array()
                .ok_or_else(|| AppError::Other("无效文件列表".into()))?;
            if let Some(f) = files
                .iter()
                .filter(|f| f["modId"] == pid && cf_compatible(f, l.loader, self.mc, self.channel))
                .max_by_key(|f| f["fileDate"].as_str())
            {
                break f.clone();
            }
            index += files.len() as u32;
            if files.is_empty()
                || index >= 10000
                || index as u64
                    >= page["pagination"]["totalCount"]
                        .as_u64()
                        .unwrap_or_default()
            {
                return Ok(None);
            }
        };
        let current = required(old, "displayName")?;
        let next = required(&file, "displayName")?;
        if file["id"] == fid
            || !newer(
                current,
                next,
                required(old, "fileDate")?,
                required(&file, "fileDate")?,
            )
        {
            return Ok(None);
        }
        let id = file["id"]
            .as_u64()
            .ok_or_else(|| AppError::Other("缺少文件 ID".into()))?;
        let name = required(&file, "fileName")?;
        let size = file["fileLength"].as_u64();
        validate_update(Update {
            mod_hash: l.item.mod_hash.clone(),
            mod_name: l.item.mod_info.name.clone(),
            current_version: current.into(),
            latest_version: next.into(),
            source: "curseforge",
            project_id: pid.to_string(),
            version_id: id.to_string(),
            latest_file_name: name.into(),
            file_size: size.unwrap_or_default(),
            channel: self.channel,
            changelog_preview: None,
            url: file["downloadUrl"]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| marketplace::curseforge_cdn_fallback(id, name)),
            spec: DownloadVerifySpec {
                sha512: None,
                sha1: cf_hash(&file, 1),
                md5: cf_hash(&file, 2),
                expected_size: size,
                require_zip_magic: true,
            },
        })
    }
}

fn cf_hash(f: &Value, algo: u64) -> Option<String> {
    f["hashes"].as_array()?.iter().find(|v| v["algo"] == algo)?["value"]
        .as_str()
        .map(str::to_owned)
}
fn cf_matches(f: &Value, h: &FileHashes) -> bool {
    f["fileFingerprint"] == h.curseforge_murmur2
        && f["fileLength"] == h.size
        && cf_hash(f, 1).is_some_and(|v| v.eq_ignore_ascii_case(&h.sha1))
}
fn cf_compatible(f: &Value, loader: &str, mc: &str, channel: Channel) -> bool {
    let kind = match f["releaseType"].as_u64() {
        Some(1) => "release",
        Some(2) => "beta",
        Some(3) => "alpha",
        _ => return false,
    };
    f["isAvailable"] != false
        && channel.allows(kind)
        && contains(&f["gameVersions"], loader)
        && (mc.is_empty() || contains(&f["gameVersions"], mc))
}

fn loader_for<'a>(p: &'a PresetSummary, item: &'a PresetModItem) -> AppResult<&'a str> {
    let loader = match p.loader.as_str() {
        "forge-legacy" => "forge",
        "forge" | "fabric" | "quilt" | "neoforge" => &p.loader,
        _ => match item.mod_info.loader.as_str() {
            "forge-legacy" => "forge",
            v => v,
        },
    };
    if marketplace::curseforge_loader_type(loader).is_none() {
        return Err(AppError::Other("无法确定加载器".into()));
    }
    Ok(loader)
}

pub(crate) async fn check_preset_updates_v2(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    pid: &str,
    channel: Channel,
) -> AppResult<PresetUpdateCheckResult> {
    let preset = db.get_preset_summary(pid)?;
    let mods = db.get_preset_mods(pid)?;
    let result = check(job, db, storage, &preset, &mods, channel).await?;
    job.task.wait_if_paused().await?;
    Ok(result)
}

async fn check(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    p: &PresetSummary,
    mods: &[PresetModItem],
    channel: Channel,
) -> AppResult<PresetUpdateCheckResult> {
    job.task.wait_if_paused().await?;
    let mut report = PresetUpdateCheckResult::default();
    let hashed: Vec<AppResult<Local<'_>>> = {
        let _guard = storage.begin_write()?;
        mods.par_iter()
            .map(|item| {
                Ok(Local {
                    item,
                    loader: loader_for(p, item)?,
                    hashes: cached_hashes(db, storage, &item.mod_hash, item.mod_info.file_size)?,
                })
            })
            .collect()
    };
    let mut groups = BTreeMap::new();
    for (item, row) in mods.iter().zip(&hashed) {
        match row {
            Ok(local) => groups
                .entry(local.loader)
                .or_insert_with(Vec::new)
                .push(local),
            Err(e) => report
                .skipped_mods
                .push(format!("{} · {e}", item.file_name)),
        }
    }
    let lookup = Lookup {
        db,
        storage,
        client: remote::scoped_client(&job.scheduler, reqwest::redirect::Policy::none(), true)?,
        mc: p.mc_version.trim(),
        channel,
    };
    let mut fallback = vec![];
    for group in groups.values() {
        for batch in group.chunks(100) {
            let _permit = job.permit().await?;
            job.task.set_progress(
                report.modrinth_checked,
                mods.len(),
                "正在检查 modrinth 更新",
                Some("check".into()),
                None,
                None,
            );
            report.modrinth_checked += batch.len();
            route_batch(
                "Modrinth",
                batch,
                lookup.mr_batch(batch).await,
                &mut report,
                &mut fallback,
            );
        }
    }
    if fallback.is_empty() {
        return Ok(report);
    }
    let key = match app_config::get_curseforge_api_key(db) {
        Ok(key) => key,
        Err(e) => {
            report.warnings.push(format!(
                "CurseForge 配置读取失败（{} 项）：{e}",
                fallback.len()
            ));
            None
        }
    }
    .map(|k| marketplace::sanitize_curseforge_key(&k))
    .filter(|k| !k.is_empty());
    let mut skipped = vec![];
    let reason = if let Some(key) = key {
        for batch in fallback.chunks(100) {
            let _permit = job.permit().await?;
            job.task.set_progress(
                report.curseforge_checked,
                mods.len(),
                "正在检查 curseforge 更新",
                Some("check".into()),
                None,
                None,
            );
            report.curseforge_checked += batch.len();
            route_batch(
                "CurseForge",
                batch,
                lookup.cf_batch(batch, &key).await,
                &mut report,
                &mut skipped,
            );
        }
        "未能匹配平台文件"
    } else {
        skipped = fallback;
        "Modrinth 未命中，未配置 CurseForge API Key"
    };
    report.skipped_mods.extend(
        skipped
            .iter()
            .map(|l| format!("{} · {reason}", l.item.file_name)),
    );
    Ok(report)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    mod_hash: String,
    source: String,
    project_id: String,
    version_id: String,
    channel: Channel,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ApplyUpdatesResult {
    updated_count: usize,
    failed_items: Vec<String>,
    snapshot_id: Option<String>,
    synced_to_game: bool,
    sync_error: Option<String>,
}

struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn swap(db: &Database, pid: &str, old: &str, info: &crate::models::ModInfo) -> AppResult<()> {
    db.with_conn(|c| {
        let tx = c.transaction()?;
        let changed = tx.execute(
            "UPDATE preset_mods SET mod_hash=?1,file_name=?2 WHERE preset_id=?3 AND mod_hash=?4
             AND NOT EXISTS (SELECT 1 FROM preset_mods WHERE preset_id=?3 AND mod_hash<>?4
                             AND file_name=?2 COLLATE NOCASE)",
            rusqlite::params![info.hash, info.default_file_name, pid, old],
        )?;
        if changed != 1 {
            return Err(AppError::Other("原模组已移除或目标文件名冲突".into()));
        }
        tx.execute(
            "UPDATE presets SET updated_at=?1 WHERE id=?2",
            rusqlite::params![chrono::Utc::now().to_rfc3339(), pid],
        )?;
        tx.commit()?;
        Ok(())
    })
}

fn install(
    db: &Database,
    cas: &CasStorage,
    p: &PresetSummary,
    old: &PresetModItem,
    update: &Update,
    path: &Path,
    h: &FileHashes,
) -> AppResult<()> {
    cas.verify_blob(&old.mod_hash)?;
    if old.mod_hash == h.sha256 {
        return Err(AppError::Other("新旧文件完全相同".into()));
    }
    zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let parsed = mod_parser::parse_mod_from_file(path, h.sha256.clone(), h.size);
    let mut info = parsed.info;
    let loader = loader_for(p, old)?;
    if !(info.supports_loader(loader)
        || (loader == "quilt" && info.supports_loader("fabric"))
        || (loader == "forge" && info.supports_loader("forge-legacy")))
    {
        return Err(AppError::Other("新文件缺少兼容的模组元数据".into()));
    }
    if !old.mod_info.all_loaders().is_empty() && info.mod_id != old.mod_info.mod_id {
        return Err(AppError::Other("模组 ID 与原文件不一致".into()));
    }
    if let (Ok(a), Ok(b)) = (
        semver::Version::parse(old.mod_info.version.trim_start_matches('v')),
        semver::Version::parse(info.version.trim_start_matches('v')),
    ) {
        if b.cmp_precedence(&a).is_lt() {
            return Err(AppError::Other("拒绝安装较旧的模组版本".into()));
        }
    }
    let (hash, size, _) = cas.store_blob_from_file(path)?;
    if hash != h.sha256 || size != h.size {
        return Err(AppError::Other("下载文件已变化".into()));
    }
    info.default_file_name = update.latest_file_name.clone();
    if let Some(icon) = parsed.icon_bytes {
        cas.store_icon(&info.hash, &icon)?;
    }
    db.upsert_mod(&info)?;
    db.upsert_mod_hashes(h)?;
    db.upsert_mod_source(
        &info.hash,
        update.source,
        &update.project_id,
        &update.version_id,
    )?;
    swap(db, &p.id, &old.mod_hash, &info)
}

pub(crate) async fn apply_preset_updates_v2(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    pid: &str,
    items: &[Selection],
    create_snapshot_first: bool,
    game_mods_dir: Option<&Path>,
    disabled_mode: &str,
) -> AppResult<ApplyUpdatesResult> {
    let mut result = ApplyUpdatesResult::default();
    let Some(first) = items.first() else {
        return Ok(result);
    };
    if items.iter().any(|i| i.channel != first.channel) {
        return Err(AppError::InvalidInput("请选择同一发布通道".into()));
    }
    let _pending = storage.reserve_install()?;
    let p = db.get_preset_summary(pid)?;
    let mut mods = db.get_preset_mods(pid)?;
    mods.retain(|m| items.iter().any(|i| i.mod_hash == m.mod_hash));
    // Re-resolve only selected hashes. No URL, size or digest from IPC is trusted.
    let checked = check(job, db, storage, &p, &mods, first.channel).await?;
    let client = remote::build_modpack_download_client(&job.scheduler)?;
    let mut staged = vec![];
    let mut seen = std::collections::HashSet::new();
    for (idx, item) in items.iter().enumerate() {
        job.task.wait_if_paused().await?;
        job.task.set_progress(
            idx,
            items.len(),
            "正在下载模组更新",
            Some("download".into()),
            None,
            None,
        );
        if !seen.insert(&item.mod_hash) {
            continue;
        }
        let Some(old) = mods.iter().find(|m| m.mod_hash == item.mod_hash) else {
            let msg = format!("{} · 已从预设移除", item.mod_hash);
            job.failure(&msg);
            result.failed_items.push(msg);
            continue;
        };
        let Some(update) = checked.updates.iter().find(|u| {
            u.mod_hash == item.mod_hash
                && u.source == item.source
                && u.project_id == item.project_id
                && u.version_id == item.version_id
        }) else {
            job.failure(&old.file_name);
            result.failed_items.push(format!(
                "{} · {}，请重新检查",
                old.file_name,
                checked
                    .warnings
                    .first()
                    .map(String::as_str)
                    .unwrap_or("平台或版本已变化")
            ));
            continue;
        };
        let file = Staged(
            storage
                .data_dir()
                .join(format!("{}.update.jar", uuid::Uuid::new_v4())),
        );
        match remote::download_remote_file_verified(
            job,
            &client,
            std::slice::from_ref(&update.url),
            &file.0,
            &update.latest_file_name,
            &update.spec,
        )
        .await
        {
            Ok(h) => staged.push((old, update, file, h)),
            Err(e) => result.failed_items.push(format!("{} · {e}", old.file_name)),
        }
    }
    job.task.wait_if_paused().await?;
    if staged.is_empty() {
        return Ok(result);
    }
    job.commit().await?;
    // No storage locks across network awaits. Snapshot the precise state we will modify.
    let _guard = storage.begin_write()?;
    let current = db.get_preset_summary(pid)?;
    if (current.mc_version, current.loader) != (p.mc_version.clone(), p.loader.clone()) {
        return Err(AppError::Other("预设版本或加载器已变化，请重新检查".into()));
    }
    if create_snapshot_first {
        result.snapshot_id = Some(snapshots::create_preset_snapshot(
            db,
            pid,
            "升级前自动快照",
            "before_update",
        )?);
    }
    for (old, update, file, h) in staged {
        job.task.set_progress(
            result.updated_count + result.failed_items.len() + 1,
            items.len(),
            format!("正在安装 {}", update.latest_file_name),
            Some("commit".into()),
            None,
            None,
        );
        match install(db, storage, &p, old, update, &file.0, &h) {
            Ok(()) => result.updated_count += 1,
            Err(e) => {
                job.failure(&old.file_name);
                result.failed_items.push(format!("{} · {e}", old.file_name));
            }
        }
    }
    if result.updated_count > 0 {
        match snapshots::sync_if_active(db, storage, pid, game_mods_dir, disabled_mode) {
            Ok(synced) => result.synced_to_game = synced,
            Err(e) => {
                job.failure("同步游戏目录失败");
                result.sync_error = Some(e.to_string());
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_preset(db: &Database, loader: &str) -> PresetSummary {
        db.create_preset(&crate::models::CreatePresetInput {
            name: "test".into(),
            description: String::new(),
            mc_version: "1.21".into(),
            loader: loader.into(),
            accent_color: String::new(),
        })
        .unwrap()
    }

    #[test]
    fn empty_staging_preserves_failures_without_creating_a_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = test_preset(&db, "fabric");
        // A non-empty selection whose only mod disappeared before revalidation.
        let stale = Selection {
            mod_hash: CasStorage::hash_bytes(b"removed"),
            source: "modrinth".into(),
            project_id: "example".into(),
            version_id: "new".into(),
            channel: Channel::Release,
        };
        let job = DownloadJob::test(tmp.path());
        let result = tauri::async_runtime::block_on(apply_preset_updates_v2(
            &job,
            &db,
            &cas,
            &p.id,
            &[stale],
            true,
            None,
            "omit",
        ))
        .unwrap();
        assert_eq!(result.failed_items.len(), 1);
        assert_eq!(result.updated_count, 0);
        assert!(result.snapshot_id.is_none());
        assert!(snapshots::list_preset_snapshots(&db, &p.id)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn verified_release_installs_and_rolls_back_without_trusting_another_project() {
        fabric_jar_round_trip("fabric");
    }

    #[test]
    fn quilt_preset_accepts_an_update_with_only_fabric_metadata() {
        fabric_jar_round_trip("quilt");
    }

    fn fabric_jar_round_trip(loader: &str) {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = test_preset(&db, loader);
        let jar = |version: &str| {
            let path = tmp.path().join(format!("example-{version}.jar"));
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            writer
                .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer
                .write_all(
                    json!({"schemaVersion":1,"id":"example","version":version,"name":"Example"})
                        .to_string()
                        .as_bytes(),
                )
                .unwrap();
            writer.finish().unwrap();
            path
        };
        crate::core::sync_engine::import_jar_paths(&db, &cas, &[jar("1.0.0")], Some(&p.id), |_| {})
            .unwrap();
        let old = db.get_preset_mods(&p.id).unwrap().remove(0);
        let local = Local {
            item: &old,
            loader,
            hashes: cached_hashes(&db, &cas, &old.mod_hash, old.mod_info.file_size).unwrap(),
        };
        let path = jar("2.0.0");
        let hashes = compute_file_hashes(&path).unwrap();
        let installed = json!({"id":"old","project_id":"example","version_number":"1.0.0","date_published":"2025-01-01T00:00:00Z",
            "files":[{"hashes":{"sha512":local.hashes.sha512}}]});
        let mut latest = json!({"id":"new","project_id":"other","version_number":"2.0.0","date_published":"2026-01-01T00:00:00Z",
            "loaders":[loader],"game_versions":["1.21"],"version_type":"release",
            "files":[{"filename":"example-2.0.0.jar","size":hashes.size,"hashes":{"sha512":hashes.sha512},"url":"https://cdn.modrinth.com/example.jar"}]});
        let lookup = Lookup {
            db: &db,
            storage: &cas,
            client: Client::new(),
            mc: "1.21",
            channel: Channel::Release,
        };
        let resolve =
            |v: &Value| tauri::async_runtime::block_on(lookup.mr_update(&local, &installed, v));
        assert!(resolve(&latest).is_err());
        latest["project_id"] = json!("example");
        let update = resolve(&latest).unwrap().unwrap();
        let id = snapshots::create_preset_snapshot(&db, &p.id, "before", "before_update").unwrap();
        install(&db, &cas, &p, &old, &update, &path, &hashes).unwrap();
        assert_eq!(
            db.get_preset_mods(&p.id).unwrap()[0].mod_info.version,
            "2.0.0"
        );
        assert_eq!(db.get_mod_hashes(&hashes.sha256).unwrap(), Some(hashes));
        snapshots::restore_preset_snapshot(&db, &cas, &p.id, &id, None, "omit").unwrap();
        assert_eq!(db.get_preset_mods(&p.id).unwrap()[0].mod_hash, old.mod_hash);

        // A late lookup after GC must not turn a provenance FK failure into a platform error.
        db.delete_preset(&p.id).unwrap();
        assert!(db
            .delete_orphan_mods_atomic()
            .unwrap()
            .contains(&old.mod_hash));
        assert!(resolve(&latest).unwrap().is_some());
    }

    #[test]
    fn cache_survives_reopen_and_does_not_reread_blobs() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let path = tmp.path().join("a.jar");
        std::fs::write(&path, b"test").unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        crate::core::sync_engine::import_jar_paths(&db, &cas, &[path], None, |_| {}).unwrap();
        let hash = CasStorage::hash_bytes(b"test");
        let h = cached_hashes(&db, &cas, &hash, 4).unwrap();
        assert_eq!(h.md5, "098f6bcd4621d373cade4e832627b4f6");
        assert_eq!(h.sha512.len(), 128);
        let mut file = json!({"fileFingerprint": h.curseforge_murmur2, "fileLength":4,
            "hashes":[{"algo":1,"value":h.sha1}]});
        assert!(cf_matches(&file, &h));
        file["hashes"][0]["value"] = json!("colliding-fingerprint");
        assert!(!cf_matches(&file, &h));
        assert_eq!(
            h.curseforge_murmur2,
            crate::core::modpack::hash::curseforge_murmur2_bytes(b"test")
        );
        drop(db);
        let db = Database::open(&cas.db_path()).unwrap();
        assert_eq!(db.get_mod_hashes(&hash).unwrap(), Some(h.clone()));
        db.with_conn(|c| {
            c.execute("UPDATE mod_hashes SET computed_at='cached'", [])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(cached_hashes(&db, &cas, &hash, 4).unwrap(), h);
        assert_eq!(
            db.with_conn(|c| Ok(c
                .query_row("SELECT computed_at FROM mod_hashes", [], |r| r
                    .get::<_, String>(0))?))
                .unwrap(),
            "cached"
        );
    }
    #[test]
    fn swap_keeps_disabled_state_and_rejects_stale_selection() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let pid = db
            .create_preset(&crate::models::CreatePresetInput {
                name: "preset".into(),
                description: String::new(),
                mc_version: "1.21".into(),
                loader: "fabric".into(),
                accent_color: String::new(),
            })
            .unwrap()
            .id;
        let path = tmp.path().join("a.jar.disabled");
        std::fs::write(&path, b"test").unwrap();
        crate::core::sync_engine::import_jar_paths(&db, &cas, &[path], Some(&pid), |_| {}).unwrap();
        let old = db.get_preset_mods(&pid).unwrap().remove(0);
        let mut info = old.mod_info.clone();
        info.hash = cas.store_blob_from_bytes(b"new").unwrap().0;
        info.supported_loaders = vec![
            crate::models::ModLoader::Fabric,
            crate::models::ModLoader::Quilt,
        ];
        db.upsert_mod(&info).unwrap();
        swap(&db, &pid, &old.mod_hash, &info).unwrap();
        assert!(swap(&db, &pid, &old.mod_hash, &info).is_err());
        let item = db.get_preset_mods(&pid).unwrap().remove(0);
        assert!(!item.enabled);
        assert_eq!(item.mod_info.supported_loaders, info.supported_loaders);
        db.upsert_mod_source(&info.hash, "curseforge", "123", "456")
            .unwrap();
        db.upsert_mod_source(&info.hash, "modrinth", "pid", "vid")
            .unwrap();
        assert_eq!(
            db.with_conn(|c| Ok(c.query_row(
                "SELECT file_id FROM mod_sources WHERE source='curseforge'",
                [],
                |r| r.get::<_, String>(0)
            )?))
            .unwrap(),
            "456"
        );
    }
    #[test]
    fn platform_filters_reject_mismatched_loaders_and_previews() {
        let mr = json!({"loaders":["fabric"],"game_versions":["1.21"],"version_type":"beta"});
        let cf = json!({"gameVersions":["Fabric","1.21"],"releaseType":2});
        assert!(mr_compatible(&mr, "fabric", "1.21", Channel::Beta));
        assert!(!mr_compatible(&mr, "fabric", "1.21", Channel::Release));
        assert!(!cf_compatible(&cf, "forge", "1.21", Channel::Alpha));
        assert!(!cf_compatible(&cf, "fabric", "1.20", Channel::Alpha));
        assert!(cf_compatible(&cf, "fabric", "1.21", Channel::Beta));
    }
    #[test]
    fn channels_are_inclusive() {
        assert!(!Channel::Release.allows("beta"));
        assert!(Channel::Beta.allows("release"));
        assert!(Channel::Beta.allows("beta"));
        assert!(!Channel::Beta.allows("alpha"));
        assert!(Channel::Alpha.allows("alpha"));
        assert!(!Channel::Alpha.allows("unknown"));
    }
    #[test]
    fn platform_failure_falls_back_without_discarding_success() {
        let mut report = PresetUpdateCheckResult::default();
        let mut fallback = vec![];
        route_batch(
            "Modrinth",
            &[1, 2],
            Err(AppError::Other("offline".into())),
            &mut report,
            &mut fallback,
        );
        assert_eq!(fallback, [1, 2]);
        route_batch(
            "CurseForge",
            &fallback,
            Ok(vec![Some(Ok(None)), None]),
            &mut report,
            &mut vec![],
        );
        assert_eq!(report.checked_count, 1);
        assert!(report.warnings[0].contains("offline"));
        assert!(report.warnings[0].contains('2'));
        route_batch(
            "CurseForge",
            &[2],
            Err(AppError::Other("timeout".into())),
            &mut report,
            &mut vec![],
        );
        assert_eq!(report.checked_count, 1);
        assert_eq!(report.warnings.len(), 2);
    }
    #[test]
    fn reject_downgrades_even_when_republished() {
        assert!(!newer(
            "Example 1.2.0",
            "Example 1.2.0-beta2",
            "2026-01-01T00:00:00Z",
            "2026-02-01T00:00:00Z"
        ));
        assert!(newer(
            "Example 1.2.0-rc2",
            "Example 1.2.0",
            "2026-01-01T00:00:00Z",
            "2026-02-01T00:00:00Z"
        ));
        assert!(!newer(
            "1.10.0",
            "1.9.9",
            "2026-01-01T00:00:00Z",
            "2026-02-01T00:00:00Z"
        ));
        assert!(!newer("1.2.0", "1.2.0-beta.2", "", ""));
        assert!(newer("fabric-build9", "fabric-build10", "", ""));
        assert!(!newer(
            "1.0.0",
            "2.0.0",
            "2026-01-01T00:00:00Z",
            "2025-01-01T00:00:00Z"
        ));
    }
}
