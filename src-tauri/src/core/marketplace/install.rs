use super::download::{download_to_temp_file, expected_file, MAX_DOWNLOAD};
use super::targets::{install_resource, TaskDir};
use super::{scheduled_client, valid_dir, validate_filename, validate_install, validate_url};
use crate::core::mod_parser::parse_mod_from_file;
use crate::core::modpack::remote::DownloadJob;
use crate::core::storage::CasStorage;
use crate::core::sync_engine;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{InstallMarketItemRequest, InstallMarketItemResult, ModInfo};
use reqwest::Client;
use std::collections::HashSet;
use std::fs::File;
use std::path::Path;
use std::time::{Duration, Instant};

pub(crate) fn sync_active(db: &Database, storage: &CasStorage, pid: &str) -> AppResult<bool> {
    let _guard = storage.begin_write()?;
    let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
    if cfg.active_preset_id.as_deref() == Some(pid) {
        if let Some(dir) = cfg.game_mods_dir {
            sync_engine::apply_preset_locked(
                db,
                storage,
                pid,
                Path::new(&dir),
                &cfg.disabled_mode,
            )?;
            return Ok(true);
        }
    }
    Ok(false)
}

async fn fetch_market_icon(job: &DownloadJob, client: &Client, icon_url: &str) -> Option<Vec<u8>> {
    const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;
    validate_url(icon_url).ok()?;
    let mut permit = job.permit().await.ok()?;
    let cancel = job.task.cancel_flag();
    let mut resp = client
        .get(icon_url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_ICON_BYTES as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        if bytes.len().saturating_add(chunk.len()) > MAX_ICON_BYTES {
            return None;
        }
        if job.task.is_paused() {
            drop(permit);
            permit = job.permit().await.ok()?;
        }
        job.scheduler
            .rate_limiter()
            .acquire(chunk.len(), Some(&cancel))
            .await
            .ok()?;
        bytes.extend_from_slice(&chunk);
    }
    crate::core::mod_parser::detect_image_mime(&bytes).map(|_| bytes)
}

fn parse_download(
    path: &Path,
    required: Option<&str>,
    loader: Option<&str>,
) -> AppResult<(ModInfo, Option<Vec<u8>>)> {
    let parsed = parse_mod_from_file(path, String::new(), path.metadata()?.len());
    if let Some(id) = required {
        if !crate::core::dep_resolver::provides_id(&parsed.info, id)
            || !crate::core::analyzer::mod_compatible_with_target(
                &parsed.info,
                loader.unwrap_or(""),
                false,
            )
        {
            return Err(AppError::InvalidInput(format!(
                "下载的 JAR 未提供兼容依赖 {id}"
            )));
        }
    }
    Ok((parsed.info, parsed.icon_bytes))
}

pub(crate) struct StagedInstall {
    source: Option<TaskDir>,
    info: Option<ModInfo>,
    name: String,
    icon: Option<Vec<u8>>,
}

impl StagedInstall {
    pub(crate) fn commit(
        mut self,
        db: &Database,
        storage: &CasStorage,
        req: &InstallMarketItemRequest,
    ) -> AppResult<Option<ModInfo>> {
        let _guard = storage.begin_write()?;
        let Some(mut info) = self.info.take() else {
            let dir = self
                .source
                .as_ref()
                .ok_or_else(|| AppError::Other("缺少资源暂存文件".into()))?;
            let installed_path = install_resource(req, &dir.path.join(&self.name))?;
            let asset_kind = match req.project_type.as_str() {
                "shader" => Some(crate::core::asset_updates::AssetUpdateKind::Shaderpacks),
                "resourcepack" => Some(crate::core::asset_updates::AssetUpdateKind::Resourcepacks),
                "datapack" => Some(crate::core::asset_updates::AssetUpdateKind::Datapacks),
                _ => None,
            };
            if let Some(kind) = asset_kind {
                if let Err(err) = crate::core::asset_updates::record_installed_asset_source(
                    db,
                    &installed_path,
                    kind,
                    &req.source,
                    &req.project_id,
                    &req.version_id,
                ) {
                    eprintln!(
                        "记录非模组资源来源失败 ({}): {err}",
                        installed_path.display()
                    );
                }
            }
            return Ok(None);
        };
        if let Some(dir) = self.source {
            storage.store_blob_from_reader(
                &mut File::open(dir.path.join(&self.name))?,
                MAX_DOWNLOAD,
                Some(&info.hash),
            )?;
            if let Some(icon) = self.icon {
                if info.has_icon {
                    storage.store_icon(&info.hash, &icon)?;
                } else {
                    info.has_icon = storage.store_icon(&info.hash, &icon).is_ok();
                }
            }
            db.upsert_mod(&info)?;
        } else {
            storage.verify_blob(&info.hash)?;
        }
        if req.target_kind == "preset" {
            db.add_mod_to_preset(
                req.target_preset_id.as_deref().unwrap_or_default(),
                &info.hash,
                &self.name,
                true,
            )?;
        } else if req.target_kind == "version" {
            storage.materialize_blob(
                &info.hash,
                &valid_dir(req.target_mods_dir.as_deref())?.join(&self.name),
            )?;
        }
        Ok(Some(info))
    }
}

pub(crate) async fn stage_single(
    job: &DownloadJob,
    req: &InstallMarketItemRequest,
    key: Option<&str>,
    required: Option<&str>,
    position: (usize, usize),
) -> AppResult<StagedInstall> {
    validate_install(req)?;
    let client = scheduled_client(&job.scheduler)?;
    let name = &req.file_name;
    let expected = {
        let _permit = job.permit().await?;
        expected_file(
            &client,
            &req.source,
            &req.project_id,
            &req.version_id,
            key,
            (name, &req.download_url),
            validate_filename,
        )
        .await?
    };
    let temp = TaskDir::create(std::env::temp_dir().join("craftshelf-downloads"))?;
    let path = temp.path.join(name);
    let sha256 = download_to_temp_file(job, &req.download_url, &path, expected, position).await?;
    job.task.wait_if_paused().await?;
    let (info, icon) = if req.project_type == "mod" {
        let (mut info, mut icon) = parse_download(&path, required, req.loader.as_deref())?;
        info.hash = sha256;
        if icon.is_none() {
            if let Some(url) = req.icon_url.as_deref() {
                icon = fetch_market_icon(job, &client, url).await;
            }
        }
        (Some(info), icon)
    } else {
        (None, None)
    };
    Ok(StagedInstall {
        source: Some(temp),
        info,
        name: name.clone(),
        icon,
    })
}

async fn stage_dependency(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    req: &InstallMarketItemRequest,
    dep: &crate::models::ResolvedDependencyItem,
    key: Option<&str>,
    required: Option<&str>,
    position: (usize, usize),
) -> AppResult<StagedInstall> {
    job.task.wait_if_paused().await?;
    let missing = || AppError::InvalidInput(format!("依赖 {} 缺少安装信息", dep.name));
    if dep.status == "in_library" {
        let hash = dep.local_mod_hash.as_deref().ok_or_else(missing)?;
        let info = crate::core::dep_resolver::check_reuse(
            db,
            storage,
            hash,
            required,
            req.loader.as_deref(),
        )?;
        return Ok(StagedInstall {
            source: None,
            name: info.default_file_name.clone(),
            info: Some(info),
            icon: None,
        });
    }
    let sub = InstallMarketItemRequest {
        source: dep.source.clone(),
        project_id: dep.project_id.clone(),
        version_id: dep.matched_version_id.clone().ok_or_else(missing)?,
        file_name: dep.matched_file_name.clone().ok_or_else(missing)?,
        download_url: dep.matched_download_url.clone().ok_or_else(missing)?,
        icon_url: dep.icon_url.clone(),
        project_type: "mod".into(),
        target_kind: req.target_kind.clone(),
        target_preset_id: req.target_preset_id.clone(),
        target_mods_dir: req.target_mods_dir.clone(),
        target_save_name: None,
        target_version_dir: None,
        auto_sync_preset: false,
        install_dependencies: false,
        selected_dependencies: None,
        loader: req.loader.clone(),
        mc_version: req.mc_version.clone(),
    };
    stage_single(job, &sub, key, required, position).await
}

pub(super) fn installable_dependency(kind: &str, explicitly_selected: bool) -> bool {
    kind == "required" || (explicitly_selected && kind == "optional")
}

pub(crate) async fn install_market_item(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    req: &InstallMarketItemRequest,
    cf_api_key: Option<&str>,
) -> AppResult<InstallMarketItemResult> {
    use crate::core::dep_resolver::{
        is_builtin_mod_id, resolve_market_dependencies, try_search_by_mod_id, LocalInstallIndex,
    };
    use crate::models::ResolveDependenciesRequest;
    let start = Instant::now();
    validate_install(req)?;
    let mut installed_files: Vec<String> = Vec::new();
    let mut skipped_existing = 0;
    let mut reused_from_library = 0;
    let mut auto_discovered_from_jar = Vec::new();
    let mut unresolved_dependencies = Vec::new();
    let mut staged = Vec::new();
    let audit = req.install_dependencies && req.project_type == "mod";
    let deps = if !audit {
        Vec::new()
    } else if let Some(selected) = &req.selected_dependencies {
        selected
            .iter()
            .filter(|d| installable_dependency(&d.dependency_type, true))
            .cloned()
            .collect()
    } else {
        resolve_market_dependencies(
            &job.scheduler,
            Some(&job.task),
            db,
            &ResolveDependenciesRequest {
                source: req.source.clone(),
                project_id: req.project_id.clone(),
                project_name: req.file_name.clone(),
                version_id: req.version_id.clone(),
                mc_version: req.mc_version.clone(),
                loader: req.loader.clone(),
                target_kind: req.target_kind.clone(),
                target_preset_id: req.target_preset_id.clone(),
                target_mods_dir: req.target_mods_dir.clone(),
            },
            cf_api_key,
        )
        .await?
        .items
        .into_iter()
        .filter(|d| installable_dependency(&d.dependency_type, false))
        .collect()
    };
    for dep in deps.iter().filter(|d| d.status == "missing") {
        if let Some(url) = dep.matched_download_url.as_deref() {
            validate_url(url)?;
        }
        if let Some(name) = dep.matched_file_name.as_deref() {
            validate_filename(name)?;
        }
    }
    let mut seen = HashSet::from([req.download_url.clone()]);
    let total = deps.len() + 1;
    staged.push((
        stage_single(job, req, cf_api_key, None, (1, total)).await?,
        None,
    ));

    for (i, dep) in deps.iter().enumerate() {
        if dep.status == "installed"
            || dep
                .matched_download_url
                .as_ref()
                .is_some_and(|u| dep.status != "in_library" && !seen.insert(u.clone()))
        {
            skipped_existing += 1;
            continue;
        }
        if dep.status == "unavailable" {
            unresolved_dependencies.push(dep.name.clone());
            continue;
        }
        let item =
            stage_dependency(job, db, storage, req, dep, cf_api_key, None, (i + 2, total)).await?;
        staged.push((item, None));
    }
    if audit {
        let parsed: Vec<_> = staged.iter().filter_map(|(s, _)| s.info.clone()).collect();
        let mut index = LocalInstallIndex::try_build(
            db,
            &req.target_kind,
            req.target_preset_id.as_deref(),
            req.target_mods_dir.as_deref(),
            req.loader.as_deref(),
        )?;
        for info in &parsed {
            index.mark_info(info, req.loader.as_deref());
        }
        let mut checked = HashSet::new();
        let target_loader = req.loader.as_deref().unwrap_or("");
        for parent in &parsed {
            for d in &parent.dependencies {
                let id = &d.mod_id;
                if !d.mandatory
                    || d.kind != "depends"
                    || !crate::core::analyzer::dep_applies_to_target(
                        parent,
                        d,
                        target_loader,
                        index.has_connector,
                    )
                    || is_builtin_mod_id(id)
                    || index.has_id(id)
                    || !checked.insert(id.to_ascii_lowercase())
                {
                    continue;
                }
                job.task.wait_if_paused().await?;
                let result = try_search_by_mod_id(
                    &job.scheduler,
                    Some(&job.task),
                    id,
                    &parent.name,
                    req.mc_version.as_deref(),
                    req.loader.as_deref(),
                    &index,
                    cf_api_key,
                )
                .await;
                let dep = match result {
                    Ok(Some(dep))
                        if dep.status != "unavailable"
                            && installable_dependency(&dep.dependency_type, false) =>
                    {
                        dep
                    }
                    Err(err) => {
                        unresolved_dependencies.push(format!("{id} ({err})"));
                        continue;
                    }
                    _ => {
                        unresolved_dependencies.push(id.clone());
                        continue;
                    }
                };
                match stage_dependency(job, db, storage, req, &dep, cf_api_key, Some(id), (1, 1))
                    .await
                {
                    Ok(item) => {
                        if let Some(info) = &item.info {
                            index.mark_info(info, req.loader.as_deref());
                        }
                        staged.push((item, Some(dep.name)));
                    }
                    Err(err) => unresolved_dependencies.push(format!("{id} ({err})")),
                }
            }
        }
    }
    job.commit().await?;
    for (item, optional) in staged {
        let name = item.name.clone();
        let reused = item.source.is_none();
        match item.commit(db, storage, req) {
            Ok(_) => {
                reused_from_library += usize::from(reused);
                installed_files.push(name);
                if let Some(dep) = optional {
                    auto_discovered_from_jar.push(dep);
                }
            }
            Err(e) if optional.is_some() => unresolved_dependencies.push(format!("{name} ({e})")),
            Err(e) => return Err(e),
        }
    }
    for msg in &unresolved_dependencies {
        job.failure(msg);
    }
    let dependencies_installed = installed_files.len() - 1;
    let synced_to_game =
        if req.project_type == "mod" && req.target_kind == "preset" && req.auto_sync_preset {
            sync_active(
                db,
                storage,
                req.target_preset_id.as_deref().unwrap_or_default(),
            )?
        } else {
            false
        };

    Ok(InstallMarketItemResult {
        installed_files,
        dependencies_installed,
        reused_from_library,
        skipped_existing,
        auto_discovered_from_jar,
        unresolved_dependencies,
        synced_to_game,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}
