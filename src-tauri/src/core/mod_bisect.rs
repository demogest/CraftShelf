//! A session freezes the enabled catalog and dependency edges at start. Only
//! explicit disable may change preset rows and sync the active game directory.
use super::analyzer::{
    dep_applies_to_target, fabric_api_satisfied, fabric_component, is_sinytra_connector,
    mod_compatible_with_target, runtime_id,
};
use super::dep_resolver::exact_manifest_aliases;
use super::game_launcher::RunningGameRegistry;
use super::storage::{normalize_path_for_compare, CasStorage};
use super::version_scanner::safe_join_under;
use super::{destructive_guard, fs_safety, snapshots, sync_engine};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{ModLoader, PresetModItem};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const SESSION_KEY: &str = "mod_bisect_active_session";
const UNDO_LIMIT: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartBisectRequest {
    pub preset_id: String,
    #[serde(default)]
    pub pinned_good_hashes: Vec<String>,
    pub version_dir: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BisectModSummary {
    pub mod_hash: String,
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub file_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BisectStatus {
    Running,
    CulpritFound,
    InteractionConflict,
    NoCulprit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BisectVerdict {
    Good,
    Bad,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BisectStepHistoryEntry {
    pub step_number: usize,
    pub verdict: BisectVerdict,
    pub tested_count: usize,
    pub auto_included_dep_count: usize,
    pub remaining_suspect_count: usize,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BisectSessionState {
    pub session_id: String,
    pub preset_id: String,
    pub preset_name: String,
    pub status: BisectStatus,
    pub step_number: usize,
    pub estimated_total_steps: usize,
    pub total_enabled_mods: usize,
    pub temp_copy_dir: String,
    pub temp_mods_dir: String,
    pub pinned_good_mods: Vec<BisectModSummary>,
    pub suspect_pool: Vec<BisectModSummary>,
    pub current_test_mods: Vec<BisectModSummary>,
    pub current_auto_deps: Vec<BisectModSummary>,
    pub excluded_mods: Vec<BisectModSummary>,
    pub culprit_mods: Vec<BisectModSummary>,
    pub history: Vec<BisectStepHistoryEntry>,
    pub can_undo: bool,
    pub summary_message: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisableCulpritsResult {
    pub snapshot_id: String,
    pub disabled_hashes: Vec<String>,
    pub disabled_names: Vec<String>,
}

// Sorted indices into one immutable catalog keep undo frames small.
type Selection = BTreeSet<usize>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Frame {
    pool: Selection,
    raw: Selection,
    right: bool,
    good_side: Option<bool>,
    status: BisectStatus,
    inseparable: bool,
}

impl Frame {
    fn new(pool: Selection) -> Self {
        let raw = pool.iter().copied().take(pool.len().div_ceil(2)).collect();
        Self {
            pool,
            raw,
            right: false,
            good_side: None,
            status: BisectStatus::Running,
            inseparable: false,
        }
    }

    fn switch_side(&mut self) {
        if self.pool.len() > 1 {
            self.raw = &self.pool - &self.raw;
            self.right = !self.right;
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    session_id: String,
    preset_id: String,
    preset_name: String,
    created_at: String,
    mods: Vec<BisectModSummary>,
    edges: Vec<Selection>,
    pinned: Selection,
    frame: Frame,
    history: Vec<BisectStepHistoryEntry>,
    undo: VecDeque<Frame>,
}

fn dependency_graph(items: &[PresetModItem], target: &str) -> Vec<Selection> {
    let connector = items.iter().any(|m| is_sinytra_connector(&m.mod_info));
    let mut providers: HashMap<String, Selection> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        let info = &item.mod_info;
        if info.loader == ModLoader::Unknown || !mod_compatible_with_target(info, target, connector)
        {
            continue;
        }
        let mut provide = |id: &str| {
            providers
                .entry(id.trim().to_ascii_lowercase())
                .or_default()
                .insert(index);
        };
        provide(&info.mod_id);
        for dep in &info.dependencies {
            if dep.kind == "provides" && dep_applies_to_target(info, dep, target, connector) {
                provide(&dep.mod_id);
            }
        }
    }

    let mut edges = vec![Selection::new(); items.len()];
    for (index, item) in items.iter().enumerate() {
        let info = &item.mod_info;
        if info.loader != ModLoader::Unknown && !mod_compatible_with_target(info, target, connector)
        {
            continue;
        }
        for dep in &info.dependencies {
            if dep.kind != "depends"
                || !dep.mandatory
                || runtime_id(&dep.mod_id)
                || !dep_applies_to_target(info, dep, target, connector)
            {
                continue;
            }
            let id = dep.mod_id.trim().to_ascii_lowercase();
            let found = exact_manifest_aliases(&id)
                .into_iter()
                .find_map(|alias| providers.get(&alias));
            if let Some(matches) = found {
                edges[index].extend(matches);
            } else if fabric_component(&id)
                && fabric_api_satisfied(|key| providers.contains_key(key))
            {
                if let Some(api) = ["fabric-api", "fabric_api", "fabric"]
                    .iter()
                    .find_map(|key| providers.get(*key))
                {
                    edges[index].extend(api);
                }
            }
        }
    }
    edges
}

fn closure(edges: &[Selection], seeds: &Selection) -> Selection {
    let mut result = seeds.clone();
    let mut pending: Vec<_> = seeds.iter().copied().collect();
    while let Some(index) = pending.pop() {
        for &dep in &edges[index] {
            if result.insert(dep) {
                pending.push(dep);
            }
        }
    }
    result
}

fn catalog(items: Vec<PresetModItem>) -> AppResult<Vec<BisectModSummary>> {
    let mut names = HashSet::new();
    let mut mods = Vec::with_capacity(items.len());
    for item in items {
        let mut file_name = fs_safety::sanitize_single_filename(&item.file_name)?;
        if !file_name.to_ascii_lowercase().ends_with(".jar") {
            file_name.push_str(".jar");
        }
        if !names.insert(file_name.to_lowercase()) {
            let stem = &file_name[..file_name.len() - 4];
            let mut suffix = 2;
            loop {
                let candidate = format!("{stem}-{suffix}.jar");
                if names.insert(candidate.to_lowercase()) {
                    file_name = candidate;
                    break;
                }
                suffix += 1;
            }
        }
        mods.push(BisectModSummary {
            mod_hash: item.mod_hash,
            mod_id: item.mod_info.mod_id,
            name: item.mod_info.name,
            version: item.mod_info.version,
            file_name,
        });
    }
    Ok(mods)
}

impl Session {
    fn active(&self) -> Selection {
        &self.pinned | &closure(&self.edges, &self.frame.raw)
    }

    // A half may pull in the entire pool. Greedily build a maximal proper
    // closed subset. Its complement consists of dependents that force the
    // omitted group. If even a singleton forces everything, it is a cycle.
    fn resplit(&mut self) {
        let pool = &self.frame.pool;
        let mut proper = Selection::new();
        for &index in pool {
            if proper.contains(&index) {
                continue;
            }
            let extra = &closure(&self.edges, &Selection::from([index])) & pool;
            let candidate = &proper | &extra;
            if candidate.len() < pool.len() {
                proper = candidate;
            }
        }
        let already_good = self.frame.good_side == Some(!self.frame.right)
            && proper.is_subset(&closure(&self.edges, &(pool - &self.frame.raw)));
        if proper.is_empty() || already_good {
            self.frame.status = BisectStatus::InteractionConflict;
            self.frame.inseparable = true;
        } else {
            self.frame.raw = proper;
            self.frame.right = false;
            self.frame.good_side = None;
        }
    }

    fn record(&mut self, verdict: BisectVerdict) -> AppResult<()> {
        if self.frame.status != BisectStatus::Running {
            return Err(AppError::InvalidInput(
                "排查已结束，可撤销上一步后重试".into(),
            ));
        }
        self.undo.push_back(self.frame.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.pop_front();
        }
        let active = self.active();
        let auto_count = active.len() - self.pinned.len() - self.frame.raw.len();
        let tested = &active & &self.frame.pool;
        match verdict {
            BisectVerdict::Skip => self.frame.switch_side(),
            BisectVerdict::Good if self.frame.pool.len() == 1 => {
                self.frame.status = BisectStatus::NoCulprit;
            }
            BisectVerdict::Good if self.frame.good_side == Some(!self.frame.right) => {
                self.frame.status = BisectStatus::InteractionConflict;
            }
            BisectVerdict::Good => {
                self.frame.good_side = Some(self.frame.right);
                self.frame.switch_side();
            }
            BisectVerdict::Bad if tested.len() == 1 => {
                self.frame.pool = tested;
                self.frame.status = BisectStatus::CulpritFound;
            }
            BisectVerdict::Bad if tested == self.frame.pool => self.resplit(),
            BisectVerdict::Bad => self.frame = Frame::new(tested),
        }
        self.history.push(BisectStepHistoryEntry {
            step_number: self.history.len() + 1,
            verdict,
            tested_count: active.len(),
            auto_included_dep_count: auto_count,
            remaining_suspect_count: self.frame.pool.len(),
            recorded_at: Utc::now().to_rfc3339(),
        });
        Ok(())
    }

    fn state(&self, dir: &Path) -> BisectSessionState {
        let frame = &self.frame;
        let active = self.active();
        let auto = &(&active - &self.pinned) - &frame.raw;
        let select = |indices: &Selection| -> Vec<_> {
            indices.iter().map(|&i| self.mods[i].clone()).collect()
        };
        let running = frame.status == BisectStatus::Running;
        let step_number = self.history.len() + usize::from(running);
        let count = frame.pool.len();
        let remaining = if running {
            count.next_power_of_two().ilog2() as usize
        } else {
            0
        };
        let summary_message = match frame.status {
            BisectStatus::Running => format!(
                "第 {step_number} 步：请在临时副本中测试 {} 个模组（自动补入 {} 个依赖），记录问题是否复现。",
                active.len(), auto.len()
            ),
            BisectStatus::CulpritFound => "已定位到单个可复现问题的模组。".into(),
            BisectStatus::InteractionConflict if frame.inseparable =>
                "依赖关系使剩余模组无法继续独立排查，请检查这些模组及其依赖的组合。".into(),
            BisectStatus::InteractionConflict =>
                "两组分别测试均未复现问题，合用时可能存在跨组交互冲突。".into(),
            BisectStatus::NoCulprit => "未复现问题，未定位到冲突模组。".into(),
        };
        BisectSessionState {
            session_id: self.session_id.clone(),
            preset_id: self.preset_id.clone(),
            preset_name: self.preset_name.clone(),
            status: frame.status,
            step_number,
            estimated_total_steps: step_number + remaining,
            total_enabled_mods: self.mods.len(),
            temp_copy_dir: dir.to_string_lossy().into_owned(),
            temp_mods_dir: dir.join("mods").to_string_lossy().into_owned(),
            pinned_good_mods: select(&self.pinned),
            suspect_pool: select(&frame.pool),
            current_test_mods: select(&active),
            current_auto_deps: select(&auto),
            excluded_mods: self
                .mods
                .iter()
                .enumerate()
                .filter(|(i, _)| !active.contains(i))
                .map(|(_, m)| m.clone())
                .collect(),
            culprit_mods: match frame.status {
                BisectStatus::CulpritFound | BisectStatus::InteractionConflict => {
                    select(&frame.pool)
                }
                _ => Vec::new(),
            },
            history: self.history.clone(),
            can_undo: !self.undo.is_empty(),
            summary_message,
            created_at: self.created_at.clone(),
            updated_at: self
                .history
                .last()
                .map_or(&self.created_at, |e| &e.recorded_at)
                .clone(),
        }
    }

    fn validate(&self) -> AppResult<()> {
        let valid = |set: &Selection| set.iter().all(|&i| i < self.mods.len());
        if self.edges.len() != self.mods.len()
            || !self.edges.iter().all(valid)
            || !valid(&self.pinned)
            || self.undo.len() > self.history.len()
            || self.undo.iter().chain([&self.frame]).any(|frame| {
                !valid(&frame.pool)
                    || !self.pinned.is_disjoint(&frame.pool)
                    || frame.raw.is_empty()
                    || !frame.raw.is_subset(&frame.pool)
            })
        {
            return Err(AppError::InvalidInput("二分排查会话数据损坏".into()));
        }
        Ok(())
    }
}

fn load(db: &Database) -> AppResult<Option<Session>> {
    let Some(json) = db.get_setting(SESSION_KEY)? else {
        return Ok(None);
    };
    let session: Session = serde_json::from_str(&json)?;
    session.validate()?;
    Ok(Some(session))
}

fn require_session(db: &Database, id: &str) -> AppResult<Session> {
    load(db)?
        .filter(|session| session.session_id == id)
        .ok_or_else(|| AppError::NotFound("排查会话不存在或已被替换".into()))
}

// Never trust a stored absolute path, including after a data directory move.
// safe_join_under rejects junctions and dangling symlinks at every component.
fn session_dir(storage: &CasStorage, id: &str) -> AppResult<PathBuf> {
    if Uuid::parse_str(id).is_err() || id.len() != 36 {
        return Err(AppError::InvalidInput("无效的排查会话 ID".into()));
    }
    safe_join_under(storage.data_dir(), &format!("bisect_sessions/{id}"))
}

fn copy_options(source: &Path, dir: &Path) -> AppResult<()> {
    if !source.is_dir() {
        return Ok(());
    }
    for name in ["options.txt", "optionsof.txt", "servers.dat"] {
        let src = safe_join_under(source, name)?;
        if src.is_file() && src.metadata()?.len() <= 1024 * 1024 {
            fs::copy(src, safe_join_under(dir, name)?)?;
        }
    }
    Ok(())
}

fn remove_session_dir(storage: &CasStorage, id: &str) -> AppResult<()> {
    let dir = session_dir(storage, id)?;
    if dir.try_exists()? {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

// Build a fresh directory so a stale file (even a hard link) is never
// overwritten. Keep the previous set until the new session JSON is durable.
fn publish(
    db: &Database,
    storage: &CasStorage,
    session: &Session,
) -> AppResult<BisectSessionState> {
    let dir = session_dir(storage, &session.session_id)?;
    let mods = safe_join_under(&dir, "mods")?;
    let state = session.state(&dir);
    let json = serde_json::to_string(session)?;
    let stage = safe_join_under(&dir, &format!(".next-{}", Uuid::new_v4()))?;
    let old = safe_join_under(&dir, &format!(".old-{}", Uuid::new_v4()))?;
    let replacing = mods.try_exists()?;
    fs::create_dir(&stage)?;
    let result = (|| -> AppResult<()> {
        for item in &state.current_test_mods {
            let name = fs_safety::sanitize_single_filename(&item.file_name)?;
            let dest = safe_join_under(&stage, &name)?;
            if dest.try_exists()? {
                return Err(AppError::Conflict(format!("临时模组文件名冲突：{name}")));
            }
            fs::copy(storage.verify_blob(&item.mod_hash)?, dest)?;
        }
        if replacing {
            fs::rename(&mods, &old)?;
        }
        if let Err(e) = fs::rename(&stage, &mods) {
            if replacing {
                fs::rename(&old, &mods)?;
            }
            return Err(e.into());
        }
        if let Err(e) = db.set_setting(SESSION_KEY, Some(&json)) {
            fs::rename(&mods, &stage)?;
            if replacing {
                fs::rename(&old, &mods)?;
            }
            return Err(e);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    } else if replacing {
        // A locked old jar can be removed when the whole session is closed.
        let _ = fs::remove_dir_all(&old);
    }
    result?;
    Ok(state)
}

pub fn start_mod_bisect(
    db: &Database,
    storage: &CasStorage,
    request: StartBisectRequest,
) -> AppResult<BisectSessionState> {
    let _guard = storage.begin_write()?;
    let preset = db.get_preset_summary(&request.preset_id)?;
    let mut items = db.get_preset_mods(&preset.id)?;
    items.retain(|item| item.enabled);
    items.sort_by(|a, b| {
        (&a.mod_info.mod_id, &a.file_name, &a.mod_hash).cmp(&(
            &b.mod_info.mod_id,
            &b.file_name,
            &b.mod_hash,
        ))
    });
    let edges = dependency_graph(&items, &preset.loader);
    let mods = catalog(items)?;
    let mut requested: HashSet<_> = request.pinned_good_hashes.into_iter().collect();
    let seeds = mods
        .iter()
        .enumerate()
        .filter_map(|(i, m)| requested.remove(&m.mod_hash).then_some(i))
        .collect();
    if !requested.is_empty() {
        return Err(AppError::InvalidInput(
            "固定模组必须在当前预设中启用".into(),
        ));
    }
    let pinned = closure(&edges, &seeds);
    let pool: Selection = (0..mods.len()).filter(|i| !pinned.contains(i)).collect();
    if pool.is_empty() {
        return Err(AppError::InvalidInput(
            "至少需要一个未固定的已启用模组（固定模组的依赖也会固定）".into(),
        ));
    }
    let session = Session {
        session_id: Uuid::new_v4().to_string(),
        preset_id: preset.id,
        preset_name: preset.name,
        created_at: Utc::now().to_rfc3339(),
        mods,
        edges,
        pinned,
        frame: Frame::new(pool),
        history: Vec::new(),
        undo: VecDeque::new(),
    };
    let root = safe_join_under(storage.data_dir(), "bisect_sessions")?;
    let source = request
        .version_dir
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(Path::new);
    if let Some(source) = source.filter(|dir| dir.is_dir()) {
        let source = normalize_path_for_compare(&fs::canonicalize(source)?);
        let sessions = normalize_path_for_compare(&root);
        if source.starts_with(&sessions) || sessions.starts_with(&source) {
            return Err(AppError::InvalidInput(
                "原游戏目录不能与排查工作区重叠".into(),
            ));
        }
    }
    if let Some(previous) = load(db)? {
        remove_session_dir(storage, &previous.session_id)?;
        db.set_setting(SESSION_KEY, None)?;
    }
    fs::create_dir_all(root)?;
    let dir = session_dir(storage, &session.session_id)?;
    fs::create_dir(&dir)?;
    let result = (|| {
        if let Some(source) = source {
            copy_options(source, &dir)?;
        }
        publish(db, storage, &session)
    })();
    if result.is_err() {
        let _ = remove_session_dir(storage, &session.session_id);
    }
    result
}

pub fn get_mod_bisect_session(
    db: &Database,
    storage: &CasStorage,
    preset_id: Option<&str>,
) -> AppResult<Option<BisectSessionState>> {
    let _guard = storage.begin_write()?;
    let Some(session) = load(db)? else {
        return Ok(None);
    };
    if preset_id.is_some_and(|id| id != session.preset_id) {
        return Ok(None);
    }
    let dir = session_dir(storage, &session.session_id)?;
    let mods = safe_join_under(&dir, "mods")?;
    if !mods.is_dir() {
        fs::create_dir_all(&dir)?;
        return publish(db, storage, &session).map(Some);
    }
    Ok(Some(session.state(&dir)))
}

pub fn record_mod_bisect_verdict(
    db: &Database,
    storage: &CasStorage,
    session_id: &str,
    verdict: BisectVerdict,
) -> AppResult<BisectSessionState> {
    let _guard = storage.begin_write()?;
    let mut session = require_session(db, session_id)?;
    session.record(verdict)?;
    publish(db, storage, &session)
}

pub fn undo_mod_bisect_step(
    db: &Database,
    storage: &CasStorage,
    session_id: &str,
) -> AppResult<BisectSessionState> {
    let _guard = storage.begin_write()?;
    let mut session = require_session(db, session_id)?;
    session.frame = session
        .undo
        .pop_back()
        .ok_or_else(|| AppError::InvalidInput("没有可撤销的排查步骤".into()))?;
    session.history.pop();
    publish(db, storage, &session)
}

pub fn finish_mod_bisect_session(
    db: &Database,
    storage: &CasStorage,
    session_id: &str,
) -> AppResult<()> {
    let _guard = storage.begin_write()?;
    let session = require_session(db, session_id)?;
    remove_session_dir(storage, &session.session_id)?;
    db.set_setting(SESSION_KEY, None)
}

pub fn disable_bisect_culprits(
    db: &Database,
    storage: &CasStorage,
    running: &RunningGameRegistry,
    session_id: &str,
    mod_hashes: &[String],
) -> AppResult<DisableCulpritsResult> {
    let _guard = storage.begin_write()?;
    let session = require_session(db, session_id)?;
    let pid = &session.preset_id;
    if mod_hashes.is_empty()
        || !matches!(
            session.frame.status,
            BisectStatus::CulpritFound | BisectStatus::InteractionConflict
        )
    {
        return Err(AppError::InvalidInput("请先选择已定位的冲突模组".into()));
    }
    let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
    let target = snapshots::active_mods_dir(db, &cfg, pid)?;
    if let Some(dir) = target.as_deref() {
        destructive_guard::ensure_mods_dir_not_running(running, dir, "禁用冲突模组")?;
    }
    let current = db.get_preset_mods(pid)?;
    let mut disabled_hashes = Vec::new();
    let mut disabled_names = Vec::new();
    let mut seen = HashSet::new();
    for hash in mod_hashes {
        if !seen.insert(hash) {
            continue;
        }
        let item = current
            .iter()
            .find(|m| m.enabled && m.mod_hash == *hash)
            .filter(|_| {
                session
                    .frame
                    .pool
                    .iter()
                    .any(|&i| session.mods[i].mod_hash == *hash)
            })
            .ok_or_else(|| AppError::InvalidInput("只能禁用此预设中仍启用的冲突模组".into()))?;
        disabled_hashes.push(hash.clone());
        disabled_names.push(item.mod_info.name.clone());
    }
    let snapshot_id =
        snapshots::create_preset_snapshot(db, pid, "二分排查禁用前自动快照", "pre_bisect_disable")?;
    // Roll back all toggles if membership changed or cleanup failed.
    db.with_conn(|conn| {
        let tx = conn.transaction()?;
        for hash in &disabled_hashes {
            if tx.execute(
                "UPDATE preset_mods SET enabled=0 WHERE preset_id=?1 AND mod_hash=?2 AND enabled=1",
                rusqlite::params![pid, hash],
            )? != 1
            {
                return Err(AppError::Conflict("预设已变更，请重新排查".into()));
            }
        }
        tx.execute(
            "UPDATE presets SET updated_at=?1 WHERE id=?2",
            rusqlite::params![Utc::now().to_rfc3339(), pid],
        )?;
        tx.execute("DELETE FROM settings WHERE key=?1", [SESSION_KEY])?;
        remove_session_dir(storage, session_id)?;
        tx.commit()?;
        Ok(())
    })?;
    if let Some(dir) = target.as_deref() {
        sync_engine::apply_preset_locked(db, storage, pid, dir, &cfg.disabled_mode)
            .map_err(|e| AppError::Other(format!("冲突模组已禁用，但同步游戏目录失败：{e}")))?;
    }
    Ok(DisableCulpritsResult {
        snapshot_id,
        disabled_hashes,
        disabled_names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CreatePresetInput, ModDependency, ModInfo};

    struct Fixture {
        db: Database,
        storage: CasStorage,
        preset: String,
        original: PathBuf,
        _temp: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> AppResult<Self> {
            let temp = tempfile::tempdir()?;
            let storage = CasStorage::new(temp.path().join("data"))?;
            let db = Database::open(&storage.db_path())?;
            let preset = db
                .create_preset(&CreatePresetInput {
                    name: "Bisect".into(),
                    description: String::new(),
                    mc_version: "1.21".into(),
                    loader: "fabric".into(),
                    accent_color: String::new(),
                })?
                .id;
            let original = temp.path().join("game");
            fs::create_dir_all(original.join("mods"))?;
            fs::create_dir(original.join("saves"))?;
            fs::write(original.join("mods/original.jar"), "original")?;
            fs::write(original.join("options.txt"), "options")?;
            db.set_setting("active_preset_id", Some(&preset))?;
            db.set_setting("game_mods_dir", original.join("mods").to_str())?;
            Ok(Self {
                db,
                storage,
                preset,
                original,
                _temp: temp,
            })
        }

        fn add(&self, id: &str, dependencies: Vec<ModDependency>) -> AppResult<String> {
            let (hash, _) = self.storage.store_blob_from_bytes(id.as_bytes())?;
            let file = format!("{id}.jar");
            self.db.upsert_mod(&ModInfo {
                hash: hash.clone(),
                mod_id: id.into(),
                name: id.into(),
                version: "1".into(),
                loader: ModLoader::Fabric,
                supported_loaders: vec![],
                description: String::new(),
                authors: vec![],
                mc_version: None,
                license: None,
                homepage: None,
                sources: None,
                file_size: id.len() as u64,
                default_file_name: file.clone(),
                has_icon: false,
                dependencies,
                imported_at: String::new(),
                preset_count: 0,
                preset_names: vec![],
            })?;
            self.db
                .add_mod_to_preset(&self.preset, &hash, &file, true)?;
            Ok(hash)
        }

        fn start(&self, pinned_good_hashes: Vec<String>) -> AppResult<BisectSessionState> {
            start_mod_bisect(
                &self.db,
                &self.storage,
                StartBisectRequest {
                    preset_id: self.preset.clone(),
                    pinned_good_hashes,
                    version_dir: Some(self.original.to_string_lossy().into_owned()),
                },
            )
        }

        fn vote(
            &self,
            state: &BisectSessionState,
            verdict: BisectVerdict,
        ) -> AppResult<BisectSessionState> {
            record_mod_bisect_verdict(&self.db, &self.storage, &state.session_id, verdict)
        }

        fn check_original(&self) -> AppResult<()> {
            assert_eq!(fs::read_dir(self.original.join("mods"))?.count(), 1);
            assert_eq!(
                fs::read(self.original.join("mods/original.jar"))?,
                b"original"
            );
            assert_eq!(fs::read(self.original.join("options.txt"))?, b"options");
            Ok(())
        }
    }

    fn depends(id: &str) -> ModDependency {
        ModDependency {
            mod_id: id.into(),
            version_range: "*".into(),
            mandatory: true,
            kind: "depends".into(),
            loader: None,
        }
    }

    fn ids(mods: &[BisectModSummary]) -> Vec<&str> {
        mods.iter().map(|m| m.mod_id.as_str()).collect()
    }

    fn check_files(state: &BisectSessionState, expected: &[&str]) -> AppResult<()> {
        assert_eq!(ids(&state.current_test_mods), expected);
        let dir = Path::new(&state.temp_mods_dir);
        assert_eq!(dir, Path::new(&state.temp_copy_dir).join("mods"));
        assert_eq!(fs::read_dir(dir)?.count(), expected.len());
        for name in expected {
            assert_eq!(fs::read(dir.join(format!("{name}.jar")))?, name.as_bytes());
        }
        Ok(())
    }

    #[test]
    fn isolates_every_step_and_finds_one_of_eight() -> AppResult<()> {
        let f = Fixture::new()?;
        for id in ["h", "g", "f", "e", "d", "c", "b", "a"] {
            f.add(id, vec![])?;
        }
        let before = serde_json::to_value(f.db.get_preset_mods(&f.preset)?)?;
        let mut state = f.start(vec![])?;
        let dir = Path::new(&state.temp_copy_dir);
        assert!(!dir.join("saves").exists());
        assert_eq!(fs::read(dir.join("options.txt"))?, b"options");
        fs::write(dir.join("options.txt"), "changed")?;
        check_files(&state, &["a", "b", "c", "d"])?;
        fs::write(dir.join("mods/a.jar"), "local edit")?;
        f.storage
            .verify_blob(&state.current_test_mods[0].mod_hash)?;
        for (verdict, expected) in [
            (BisectVerdict::Good, vec!["e", "f", "g", "h"]),
            (BisectVerdict::Bad, vec!["e", "f"]),
            (BisectVerdict::Bad, vec!["e"]),
            (BisectVerdict::Good, vec!["f"]),
            (BisectVerdict::Bad, vec!["f"]),
        ] {
            state = f.vote(&state, verdict)?;
            check_files(&state, &expected)?;
            f.check_original()?;
            assert_eq!(
                serde_json::to_value(f.db.get_preset_mods(&f.preset)?)?,
                before
            );
        }
        assert_eq!(state.status, BisectStatus::CulpritFound);
        assert_eq!(ids(&state.culprit_mods), ["f"]);
        assert_eq!(state.history.len(), 5);
        Ok(())
    }

    #[test]
    fn resolves_transitive_provides_aliases_and_fabric_components() -> AppResult<()> {
        let f = Fixture::new()?;
        let a = f.add(
            "a",
            vec![
                depends("other_api"),
                ModDependency {
                    mandatory: false,
                    ..depends("z")
                },
                ModDependency {
                    loader: Some("forge".into()),
                    ..depends("z")
                },
            ],
        )?;
        f.add("b", vec![])?;
        f.add("c", vec![])?;
        f.add(
            "d",
            vec![
                ModDependency {
                    kind: "provides".into(),
                    ..depends("other-api")
                },
                depends("fabric-resource-loader-v0"),
            ],
        )?;
        f.add("fabric-api", vec![])?;
        f.add("z", vec![])?;
        let state = f.start(vec![])?;
        check_files(&state, &["a", "b", "c", "d", "fabric-api"])?;
        assert_eq!(ids(&state.current_auto_deps), ["d", "fabric-api"]);
        let next = f.vote(&state, BisectVerdict::Bad)?;
        assert_eq!(ids(&next.suspect_pool), ["a", "b", "c", "d", "fabric-api"]);
        assert_eq!(next.history[0].auto_included_dep_count, 2);
        let pinned = f.start(vec![a])?;
        assert!(!Path::new(&state.temp_copy_dir).exists());
        assert_eq!(ids(&pinned.pinned_good_mods), ["a", "d", "fabric-api"]);
        assert_eq!(ids(&pinned.suspect_pool), ["b", "c", "z"]);
        check_files(&pinned, &["a", "b", "c", "d", "fabric-api"])?;
        Ok(())
    }

    #[test]
    fn interaction_requires_two_good_verdicts_even_after_skip() -> AppResult<()> {
        let f = Fixture::new()?;
        f.add("a", vec![])?;
        f.add("b", vec![])?;
        let start = f.start(vec![])?;
        let right = f.vote(&start, BisectVerdict::Good)?;
        assert_eq!(ids(&right.suspect_pool), ["a", "b"]);
        let done = f.vote(&right, BisectVerdict::Good)?;
        assert_eq!(done.status, BisectStatus::InteractionConflict);
        assert_eq!(ids(&done.culprit_mods), ["a", "b"]);

        let start = f.start(vec![])?;
        let right = f.vote(&start, BisectVerdict::Skip)?;
        check_files(&right, &["b"])?;
        let left = f.vote(&right, BisectVerdict::Good)?;
        assert_eq!(left.status, BisectStatus::Running);
        check_files(&left, &["a"])?;
        let done = f.vote(&left, BisectVerdict::Good)?;
        assert_eq!(done.status, BisectStatus::InteractionConflict);
        assert_eq!(ids(&done.culprit_mods), ["a", "b"]);
        assert!(f.vote(&done, BisectVerdict::Good).is_err());
        Ok(())
    }

    #[test]
    fn full_closure_retries_dependency_alone_but_stops_on_cycles() -> AppResult<()> {
        let f = Fixture::new()?;
        f.add("a", vec![depends("b")])?;
        f.add("b", vec![])?;
        let both = f.start(vec![])?;
        check_files(&both, &["a", "b"])?;
        assert_eq!(ids(&both.current_auto_deps), ["b"]);
        let dep = f.vote(&both, BisectVerdict::Bad)?;
        check_files(&dep, &["b"])?;
        let done = f.vote(&dep, BisectVerdict::Bad)?;
        assert_eq!(ids(&done.culprit_mods), ["b"]);
        let cycle = Fixture::new()?;
        cycle.add("a", vec![depends("b")])?;
        cycle.add("b", vec![depends("a")])?;
        let stuck = cycle.vote(&cycle.start(vec![])?, BisectVerdict::Bad)?;
        assert_eq!(stuck.status, BisectStatus::InteractionConflict);
        assert_eq!(ids(&stuck.culprit_mods), ["a", "b"]);
        Ok(())
    }

    #[test]
    fn restart_and_undo_restore_exact_split_and_files() -> AppResult<()> {
        let f = Fixture::new()?;
        f.add("a", vec![])?;
        f.add("b", vec![])?;
        let start = f.start(vec![])?;
        let right = f.vote(&start, BisectVerdict::Good)?;
        let done = f.vote(&right, BisectVerdict::Bad)?;
        let db = Database::open(&f.storage.db_path())?;
        assert!(get_mod_bisect_session(&db, &f.storage, Some("other"))?.is_none());
        assert_eq!(
            get_mod_bisect_session(&db, &f.storage, Some(&f.preset))?,
            Some(done)
        );
        fs::write(Path::new(&right.temp_mods_dir).join("stale.jar"), "stale")?;
        let restored = undo_mod_bisect_step(&db, &f.storage, &start.session_id)?;
        assert_eq!(restored, right);
        check_files(&restored, &["b"])?;
        let first = undo_mod_bisect_step(&db, &f.storage, &start.session_id)?;
        assert_eq!(first, start);
        check_files(&first, &["a"])?;
        Ok(())
    }

    #[test]
    fn failed_copy_preserves_live_step() -> AppResult<()> {
        let f = Fixture::new()?;
        f.add("a", vec![])?;
        let b = f.add("b", vec![])?;
        let state = f.start(vec![])?;
        fs::remove_file(f.storage.verify_blob(&b)?)?;
        assert!(f.vote(&state, BisectVerdict::Good).is_err());
        check_files(&state, &["a"])?;
        assert_eq!(
            get_mod_bisect_session(&f.db, &f.storage, None)?,
            Some(state)
        );
        Ok(())
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn refuses_redirected_mods_directory() -> AppResult<()> {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as link;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir as link;

        let f = Fixture::new()?;
        f.add("a", vec![])?;
        f.add("b", vec![])?;
        let state = f.start(vec![])?;
        fs::remove_dir_all(&state.temp_mods_dir)?;
        let result = link(f.original.join("mods"), &state.temp_mods_dir);
        #[cfg(windows)]
        if result
            .as_ref()
            .is_err_and(|e| e.raw_os_error() == Some(1314))
        {
            return Ok(()); // No symlink privilege on this Windows host.
        }
        result?;
        assert!(matches!(
            f.vote(&state, BisectVerdict::Good),
            Err(AppError::InvalidInput(_))
        ));
        assert!(load(&f.db)?.unwrap().history.is_empty());
        finish_mod_bisect_session(&f.db, &f.storage, &state.session_id)?;
        f.check_original()
    }

    #[test]
    fn finish_removes_only_the_matching_session() -> AppResult<()> {
        let f = Fixture::new()?;
        assert!(f.start(vec![]).is_err());
        let hash = f.add("a", vec![])?;
        assert!(f.start(vec![hash]).is_err());
        let state = f.start(vec![])?;
        let done = f.vote(&state, BisectVerdict::Good)?;
        assert_eq!(done.status, BisectStatus::NoCulprit);
        assert!(finish_mod_bisect_session(&f.db, &f.storage, "../game").is_err());
        check_files(&done, &["a"])?;
        finish_mod_bisect_session(&f.db, &f.storage, &done.session_id)?;
        assert!(!Path::new(&done.temp_copy_dir).exists());
        assert!(f.db.get_setting(SESSION_KEY)?.is_none());
        f.check_original()
    }

    #[test]
    fn disable_snapshots_first_and_toggles_only_selected_culprits() -> AppResult<()> {
        let f = Fixture::new()?;
        let target = f.original.with_file_name("other").join("mods");
        f.db.set_preset_target_mods_dir(&f.preset, target.to_str())?;
        f.db.set_active_preset_for_dir(&target, &f.preset)?;
        let a = f.add("a", vec![])?;
        let b = f.add("b", vec![])?;
        let done = f.vote(&f.start(vec![])?, BisectVerdict::Bad)?;
        let running = RunningGameRegistry::default();
        let disable = |hashes: &[String]| {
            disable_bisect_culprits(&f.db, &f.storage, &running, &done.session_id, hashes)
        };
        assert!(disable(&[a.clone(), b.clone()]).is_err());
        assert!(snapshots::list_preset_snapshots(&f.db, &f.preset)?.is_empty());
        let result = disable(&[a.clone(), a.clone()])?;
        assert_eq!(result.disabled_hashes, std::slice::from_ref(&a));
        assert_eq!(result.disabled_names, ["a"]);
        let saved = snapshots::list_preset_snapshots(&f.db, &f.preset)?;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, result.snapshot_id);
        assert_eq!(saved[0].reason, "pre_bisect_disable");
        let diff = snapshots::diff_preset_snapshot(&f.db, &f.preset, &result.snapshot_id)?;
        assert_eq!(diff.toggled, ["a → 启用"]);
        let mods = f.db.get_preset_mods(&f.preset)?;
        assert!(mods.iter().any(|m| m.mod_hash == a && !m.enabled));
        assert!(mods.iter().any(|m| m.mod_hash == b && m.enabled));
        assert!(f.db.get_setting(SESSION_KEY)?.is_none());
        assert!(!Path::new(&done.temp_copy_dir).exists());
        assert_eq!(fs::read(target.join("b.jar"))?, b"b");
        assert!(!target.join("a.jar").exists());
        f.check_original()
    }
}
