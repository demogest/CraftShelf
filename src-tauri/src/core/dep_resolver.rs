use crate::core::analyzer;
use crate::core::marketplace::{self, checked_response, network_error, pinned_version};
use crate::core::marketplace::{
    get_curseforge_versions, get_modrinth_versions, sanitize_curseforge_key, scheduled_client,
    search_with_client,
};
use crate::core::mod_parser::parse_mod_from_file;
use crate::core::storage::CasStorage;
use crate::core::{download_scheduler::DownloadScheduler, task_manager::TaskHandle};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    DependencyPlan, MarketProject, MarketSearchRequest, MarketVersionFile, ModInfo, ModLoader,
    ResolveDependenciesRequest, ResolvedDependencyItem,
};
use futures_util::{stream, StreamExt};
use rayon::prelude::*;
use reqwest::Client;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::sync::{Arc, OnceLock};

const MODRINTH_API: &str = "https://api.modrinth.com/v2";

/// Well-known Minecraft core library equivalence groups.
/// Each group is `(canonical_search_query, &[all known aliases / slugs / modIds])`.
const LIB_EQUIVALENCE_GROUPS: &[(&str, &[&str])] = &[
    (
        "fabric-api",
        &["fabric", "fabric-api", "fabricapi", "fabric_api"],
    ),
    (
        "cloth-config",
        &[
            "cloth-config",
            "cloth-config2",
            "cloth_config",
            "clothconfig",
            "clothconfig2",
            "cloth-config-api",
        ],
    ),
    (
        "architectury-api",
        &["architectury", "architectury-api", "architecturyapi"],
    ),
    ("geckolib", &["geckolib"]),
    ("azurelib", &["azurelib"]),
    ("curios", &["curios", "curios-api", "curiosapi"]),
    ("trinkets", &["trinkets", "trinkets-api"]),
    ("accessories", &["accessories", "accessories-api"]),
    (
        "yet-another-config-lib",
        &[
            "yacl",
            "yet_another_config_lib",
            "yet_another_config_lib_v3",
            "yet-another-config-lib",
            "yetanotherconfiglib",
        ],
    ),
    ("owo-lib", &["owo", "owo-lib", "owolib"]),
    (
        "moonlight",
        &["moonlight", "moonlight-lib", "moonlightlib", "selene"],
    ),
    (
        "yungs-api",
        &["yungsapi", "yungs-api", "yung's api", "yungs_api"],
    ),
    ("puzzles-lib", &["puzzleslib", "puzzles-lib", "puzzles_lib"]),
    (
        "forge-config-api-port",
        &[
            "forgeconfigapiport",
            "forge-config-api-port",
            "forge_config_api_port",
        ],
    ),
    (
        "cardinal-components-api",
        &[
            "cardinal-components",
            "cardinal-components-api",
            "cardinalcomponents",
        ],
    ),
    (
        "kotlin-for-forge",
        &[
            "kotlinforforge",
            "kotlin-for-forge",
            "thedarkcolour.kotlinforforge",
            "kff",
        ],
    ),
    (
        "fabric-language-kotlin",
        &[
            "fabric-language-kotlin",
            "fabric_language_kotlin",
            "fabriclanguagekotlin",
            "flk",
        ],
    ),
    ("terrablender", &["terrablender", "terra-blender"]),
    ("citadel", &["citadel"]),
    (
        "balm",
        &["balm", "balm-fabric", "balm-forge", "balm-neoforge"],
    ),
    ("collective", &["collective"]),
    ("bookshelf", &["bookshelf"]),
    ("placebo", &["placebo"]),
    ("patchouli", &["patchouli"]),
    ("framework", &["framework"]),
    ("creativecore", &["creativecore", "creative-core"]),
    (
        "resourceful-lib",
        &["resourcefullib", "resourceful-lib", "resourceful_lib"],
    ),
    (
        "resourceful-config",
        &[
            "resourcefulconfig",
            "resourceful-config",
            "resourceful_config",
        ],
    ),
    (
        "supermartijn642s-core-lib",
        &[
            "supermartijn642corelib",
            "supermartijn642s-core-lib",
            "supermartijn642scorelib",
        ],
    ),
    (
        "supermartijn642s-config-lib",
        &[
            "supermartijn642configlib",
            "supermartijn642s-config-lib",
            "supermartijn642sconfiglib",
        ],
    ),
    ("iceberg", &["iceberg"]),
    ("prism", &["prism", "prism-lib"]),
    ("konkrete", &["konkrete"]),
    ("melody", &["melody"]),
    ("fzzy-config", &["fzzy_config", "fzzy-config", "fzzyconfig"]),
    ("smartbrainlib", &["smartbrainlib", "sbl"]),
    (
        "player-animator",
        &["playeranimator", "player-animator", "player_animator"],
    ),
    ("caelus", &["caelus", "caelus-api"]),
    ("flywheel", &["flywheel"]),
    ("ponder", &["ponder"]),
    ("the-ponderer", &["ponderer", "the-ponderer", "theponderer"]),
    ("ponderer-lib", &["ponderer-lib", "pondererlib"]),
    ("sodium", &["sodium"]),
    ("iris", &["iris"]),
    ("jei", &["jei", "just-enough-items", "justenoughitems"]),
    (
        "roughly-enough-items",
        &["rei", "roughlyenoughitems", "roughly-enough-items"],
    ),
    ("emi", &["emi"]),
    ("modmenu", &["modmenu", "mod-menu", "mod_menu"]),
    ("polylib", &["polylib"]),
    ("octolib", &["octolib", "octo-lib"]),
    ("cupboard", &["cupboard"]),
    ("corgilib", &["corgilib", "corgi-lib"]),
    ("glitchcore", &["glitchcore", "glitch-core"]),
    ("midnightlib", &["midnightlib", "midnight-lib"]),
    ("titanium", &["titanium"]),
    ("cofh-core", &["cofh_core", "cofh-core", "cofhcore"]),
    ("botarium", &["botarium"]),
    ("athena", &["athena"]),
    (
        "fusion-connected-textures",
        &["fusion", "fusion-connected-textures"],
    ),
    ("libx", &["libx"]),
    ("autoreglib", &["autoreglib", "auto-reg-lib"]),
    ("blueprint", &["blueprint", "abnormals_core"]),
    (
        "valhelsia-core",
        &["valhelsia_core", "valhelsia-core", "valhelsiacore"],
    ),
    ("ferrite-core", &["ferritecore", "ferrite-core"]),
    ("jade", &["jade"]),
    ("appleskin", &["appleskin", "apple-skin"]),
    ("create", &["create", "create-fabric"]),
];

pub fn is_builtin_mod_id(mod_id: &str) -> bool {
    analyzer::runtime_id(mod_id)
}

/// Exact manifest ID aliases (strict lowercased match against curated equivalence groups,
/// plus hyphen/underscore swap for cross-loader libraries like `cloth_config` <-> `cloth-config`).
/// Never uses loose display-name stripping so unrelated IDs like `ponder` vs `ponderer` stay distinct.
pub(crate) fn exact_manifest_aliases(id: &str) -> Vec<String> {
    let lower = id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Vec::new();
    }
    let mut out = vec![lower.clone()];
    if lower.contains('-') {
        out.push(lower.replace('-', "_"));
    }
    if lower.contains('_') {
        out.push(lower.replace('_', "-"));
    }
    for &(_, aliases) in LIB_EQUIVALENCE_GROUPS {
        if aliases.iter().any(|a| {
            let al = a.to_ascii_lowercase();
            out.iter().any(|cand| cand == &al)
        }) {
            for a in aliases {
                let al = a.to_ascii_lowercase();
                if !out.contains(&al) {
                    out.push(al);
                }
            }
        }
    }
    out
}

pub(crate) fn provides_id(info: &ModInfo, id: &str) -> bool {
    if info.loader == ModLoader::Unknown && info.supported_loaders.is_empty() {
        return false;
    }
    let aliases = exact_manifest_aliases(id);
    let matches_any = |candidate: &str| {
        let lower = candidate.trim().to_ascii_lowercase();
        aliases.iter().any(|a| a == &lower)
    };
    matches_any(&info.mod_id)
        || info
            .dependencies
            .iter()
            .any(|d| d.kind == "provides" && matches_any(&d.mod_id))
}

/// Remove bracketed/parenthetical annotations like `(Forge/NeoForge)`, `[Fabric]`, `(1.21.1)`
/// and trailing loader tags like `- Forge` / `for Fabric` before normalizing!
pub fn strip_mod_display_noise(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth_paren = 0usize;
    let mut depth_bracket = 0usize;
    let mut depth_brace = 0usize;

    for c in raw.chars() {
        match c {
            '(' | '（' => depth_paren += 1,
            ')' | '）' => depth_paren = depth_paren.saturating_sub(1),
            '[' | '【' => depth_bracket += 1,
            ']' | '】' => depth_bracket = depth_bracket.saturating_sub(1),
            '{' => depth_brace += 1,
            '}' => depth_brace = depth_brace.saturating_sub(1),
            _ if depth_paren == 0 && depth_bracket == 0 && depth_brace == 0 => out.push(c),
            _ => {}
        }
    }

    // Strip trailing " - Forge", " - Fabric", " (Edition)" etc.
    let trimmed = out.trim();
    for sep in [" - ", " | ", " :: ", " for "] {
        if let Some((left, right)) = trimmed.rsplit_once(sep) {
            let rl = right.to_lowercase();
            if rl.contains("forge")
                || rl.contains("fabric")
                || rl.contains("quilt")
                || rl.contains("neoforge")
                || rl.contains("minecraft")
                || rl.contains("edition")
            {
                return left.trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

/// Produce normalized matching keys for a mod name/slug/id.
pub fn normalized_tokens(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let cleaned = strip_mod_display_noise(raw);

    for candidate in [raw, cleaned.as_str()] {
        let base: String = candidate
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if base.is_empty() {
            continue;
        }
        out.push(base.clone());

        // Strip leading English article "the" (e.g. "the-ponderer" -> "ponderer", "the-aether" -> "aether")
        if let Some(without_the) = base.strip_prefix("the") {
            if without_the.len() >= 4 {
                out.push(without_the.to_string());
            }
        }

        // Numeric suffixes can encode incompatible library generations.
        if base == "clothconfig2" {
            out.push("clothconfig".into());
        }
        if let Some(id) = base.strip_suffix("api").filter(|s| s.len() >= 3) {
            out.push(id.to_owned());
        }
    }

    out.sort();
    out.dedup();
    out
}

struct AliasGroup {
    query: &'static str,
    tokens: Vec<String>,
}

fn alias_groups() -> &'static [AliasGroup] {
    static GROUPS: OnceLock<Vec<AliasGroup>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        LIB_EQUIVALENCE_GROUPS
            .iter()
            .map(|&(query, aliases)| {
                let mut tokens: Vec<_> =
                    aliases.iter().flat_map(|a| normalized_tokens(a)).collect();
                tokens.sort();
                tokens.dedup();
                AliasGroup { query, tokens }
            })
            .collect()
    })
}

pub fn expand_equivalence_tokens(raw: &str) -> Vec<String> {
    let mut tokens = normalized_tokens(raw);
    let initial = tokens.len();
    for group in alias_groups() {
        if group.tokens.iter().any(|t| tokens[..initial].contains(t)) {
            tokens.extend(group.tokens.iter().cloned());
        }
    }
    tokens.sort();
    tokens.dedup();
    tokens
}

pub fn canonical_search_queries(raw: &str) -> Vec<String> {
    let mut queries = Vec::new();
    let cleaned = strip_mod_display_noise(raw);
    let tokens = normalized_tokens(raw);
    if let Some(group) = alias_groups()
        .iter()
        .find(|g| g.tokens.iter().any(|t| tokens.contains(t)))
    {
        queries.push(group.query.to_owned());
    }

    if !cleaned.is_empty() {
        let spaced = cleaned.replace(['_', '-'], " ");
        if !queries.iter().any(|q| q.eq_ignore_ascii_case(&cleaned)) {
            queries.push(cleaned.clone());
        }
        if !queries.iter().any(|q| q.eq_ignore_ascii_case(&spaced)) {
            queries.push(spaced);
        }
    }
    queries
}

#[derive(Default)]
pub struct LocalInstallIndex {
    pub installed_tokens: HashSet<String>,
    pub library_by_token: HashMap<String, Arc<ModInfo>>,
    pub has_connector: bool,
}

fn loader_matches_mod(info: &ModInfo, target: Option<&str>, has_connector: bool) -> bool {
    analyzer::mod_compatible_with_target(info, target.unwrap_or(""), has_connector)
}

fn identity(id: &str) -> String {
    format!("id:{}", id.trim().to_ascii_lowercase())
}

fn insert_mod_into_token_set(
    set: &mut HashSet<String>,
    info: &ModInfo,
    target_loader: Option<&str>,
    has_connector: bool,
) {
    // Keep exact manifest IDs separate from normalized marketplace project names.
    set.insert(identity(&info.mod_id));
    set.extend(expand_equivalence_tokens(&info.mod_id));
    let target = target_loader.unwrap_or("");
    for dep in info.dependencies.iter().filter(|d| {
        d.kind == "provides" && analyzer::dep_applies_to_target(info, d, target, has_connector)
    }) {
        set.insert(identity(&dep.mod_id));
        set.extend(expand_equivalence_tokens(&dep.mod_id));
    }
}

impl LocalInstallIndex {
    pub fn build(
        db: &Database,
        target_kind: &str,
        target_preset_id: Option<&str>,
        target_mods_dir: Option<&str>,
        target_loader: Option<&str>,
    ) -> Self {
        Self::try_build(
            db,
            target_kind,
            target_preset_id,
            target_mods_dir,
            target_loader,
        )
        .unwrap_or_else(|err| {
            eprintln!("无法建立本地模组索引：{err}");
            Self::default()
        })
    }

    pub(crate) fn try_build(
        db: &Database,
        target_kind: &str,
        target_preset_id: Option<&str>,
        target_mods_dir: Option<&str>,
        target_loader: Option<&str>,
    ) -> AppResult<Self> {
        marketplace::validate_target(target_kind, target_preset_id, target_mods_dir)?;
        let mut index = Self::default();
        let summary = if target_kind == "preset" {
            Some(db.get_preset_summary(target_preset_id.unwrap_or_default())?)
        } else {
            None
        };
        let loader = summary
            .as_ref()
            .map(|s| s.loader.as_str())
            .filter(|l| !matches!(*l, "" | "mixed" | "all"))
            .or(target_loader);
        if let Some(preset) = &summary {
            let enabled: Vec<_> = db
                .get_preset_mods(&preset.id)?
                .into_iter()
                .filter(|m| m.enabled)
                .collect();
            index.has_connector = enabled
                .iter()
                .any(|m| analyzer::is_sinytra_connector(&m.mod_info));
            for m in &enabled {
                index.mark_info(&m.mod_info, loader);
            }
        } else if target_kind == "version" {
            let dir = marketplace::valid_dir(target_mods_dir)?;
            let mut jars = Vec::new();
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
                {
                    jars.push(path);
                }
            }
            // Bound peak memory while scanning a large game directory.
            let mut parsed_mods = Vec::with_capacity(jars.len());
            for batch in jars.chunks(4) {
                let mods = batch
                    .par_iter()
                    .map(|path| {
                        Ok(parse_mod_from_file(path, String::new(), path.metadata()?.len()).info)
                    })
                    .collect::<AppResult<Vec<_>>>()?;
                parsed_mods.extend(mods);
            }
            index.has_connector = parsed_mods.iter().any(analyzer::is_sinytra_connector);
            for info in &parsed_mods {
                index.mark_info(info, loader);
            }
        }
        for m in db.get_all_mods()? {
            if !loader_matches_mod(&m, loader, false) {
                continue;
            }
            if let Some(preset) = &summary {
                if m.mc_version.as_deref().is_some_and(|range| {
                    analyzer::version_matches(&preset.mc_version, range) == Some(false)
                }) {
                    continue;
                }
            }
            let mut tokens = HashSet::new();
            insert_mod_into_token_set(&mut tokens, &m, loader, false);
            let m = Arc::new(m);
            for t in tokens {
                index
                    .library_by_token
                    .entry(t)
                    .or_insert_with(|| Arc::clone(&m));
            }
        }
        Ok(index)
    }

    pub fn mark_installed(&mut self, mod_id: &str, _name: &str) {
        self.installed_tokens.insert(identity(mod_id));
        self.installed_tokens
            .extend(expand_equivalence_tokens(mod_id));
    }
    pub(crate) fn mark_info(&mut self, info: &ModInfo, loader: Option<&str>) {
        if analyzer::is_sinytra_connector(info) {
            self.has_connector = true;
        }
        if loader_matches_mod(info, loader, self.has_connector) {
            insert_mod_into_token_set(&mut self.installed_tokens, info, loader, self.has_connector);
        }
    }
    pub(crate) fn has_id(&self, id: &str) -> bool {
        let lower = id.trim().to_ascii_lowercase();
        if exact_manifest_aliases(&lower)
            .iter()
            .any(|alias| self.installed_tokens.contains(&identity(alias)))
        {
            return true;
        }
        analyzer::fabric_component(&lower)
            && analyzer::fabric_api_satisfied(|fid| self.installed_tokens.contains(&identity(fid)))
    }

    pub fn check_candidates(&self, candidates: &[&str]) -> (&'static str, Option<ModInfo>) {
        let mut all_tokens = Vec::new();
        for c in candidates {
            all_tokens.extend(expand_equivalence_tokens(c));
        }

        for t in &all_tokens {
            if self.installed_tokens.contains(t) {
                return ("installed", None);
            }
        }
        for t in &all_tokens {
            if let Some(lib_mod) = self.library_by_token.get(t) {
                return ("in_library", Some(lib_mod.as_ref().clone()));
            }
        }
        ("missing", None)
    }
}

/// Extract MC minor family, e.g. "1.21.1" -> "1.21", "1.20.4" -> "1.20".
pub fn mc_minor_family(mc_ver: &str) -> Option<String> {
    let parts: Vec<&str> = mc_ver.trim().split('.').collect();
    if parts.len() >= 2
        && parts[0].chars().all(|c| c.is_ascii_digit())
        && parts[1].chars().all(|c| c.is_ascii_digit())
    {
        Some(format!("{}.{}", parts[0], parts[1]))
    } else {
        None
    }
}

fn compatible(v: &MarketVersionFile, mc: Option<&str>, loader: Option<&str>) -> bool {
    let mc_ok = mc
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none_or(|m| v.game_versions.iter().any(|g| g == m));
    let loader_ok = match loader.unwrap_or("").trim() {
        "" | "all" | "mixed" => true,
        l => v
            .loaders
            .iter()
            .any(|x| x.eq_ignore_ascii_case(if l == "forge-legacy" { "forge" } else { l })),
    };
    mc_ok && loader_ok
}

async fn best_version(
    client: &Client,
    source: &str,
    pid: &str,
    mc: Option<&str>,
    loader: Option<&str>,
    key: Option<&str>,
) -> AppResult<Option<MarketVersionFile>> {
    let empty = HashSet::new();
    let versions = if source == "curseforge" {
        let key = key
            .map(sanitize_curseforge_key)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("缺少 CurseForge API Key".into()))?;
        get_curseforge_versions(client, &key, pid, mc, loader, &empty).await?
    } else {
        get_modrinth_versions(client, pid, mc, loader, &empty).await?
    };
    Ok(versions
        .into_iter()
        .filter(|v| compatible(v, mc, loader) && v.download_url.is_some())
        .min_by_key(|v| v.release_type != "release"))
}

/// Score how closely a remote search candidate matches a desired dependency identity.
pub fn score_candidate_match(target_tokens: &HashSet<String>, proj: &MarketProject) -> u32 {
    let mut score = 0u32;
    let slug_tokens = expand_equivalence_tokens(&proj.slug);
    let name_tokens = expand_equivalence_tokens(&proj.name);

    let slug_exact = slug_tokens.iter().any(|t| target_tokens.contains(t));
    let name_exact = name_tokens.iter().any(|t| target_tokens.contains(t));
    if slug_exact {
        score += 120;
    }
    if name_exact {
        score += 90;
    }

    // Partial containment bonus ONLY when lengths are very close (prevents "ponder" from stealing "ponderer")
    if score == 0 {
        for tt in target_tokens {
            if tt.len() < 4 {
                continue;
            }
            let close_match = slug_tokens.iter().chain(name_tokens.iter()).any(|cand| {
                let max_l = cand.len().max(tt.len());
                let min_l = cand.len().min(tt.len());
                (cand.contains(tt) || tt.contains(cand.as_str())) && min_l * 100 / max_l >= 78
            });
            if close_match {
                score += 40;
                break;
            }
        }
    }

    if score > 0 {
        // Modest popularity tie-breaker (never overrides an exact slug/name match)
        if proj.downloads >= 1_000_000 {
            score += 15;
        } else if proj.downloads >= 100_000 {
            score += 8;
        } else if proj.downloads >= 10_000 {
            score += 4;
        }
    }
    score
}

/// Cross-platform fallback search: when a dependency isn't found or has no downloadable compatible version
/// on its primary source, search the alternate platform (CurseForge <-> Modrinth) by cleaned name & aliases!
async fn cross_source_fallback(
    client: &Client,
    original_source: &str,
    name: &str,
    slug: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    cf_api_key: Option<&str>,
) -> AppResult<Option<(MarketProject, MarketVersionFile)>> {
    let alt_source = if original_source == "curseforge" {
        "modrinth"
    } else if cf_api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some()
    {
        "curseforge"
    } else {
        return Ok(None);
    };

    let target_tokens: HashSet<String> = expand_equivalence_tokens(name)
        .into_iter()
        .chain(expand_equivalence_tokens(slug))
        .collect();

    let queries = canonical_search_queries(name);
    for q in queries.into_iter().take(2) {
        let req = MarketSearchRequest {
            query: q,
            source: alt_source.to_string(),
            project_type: "mod".to_string(),
            mc_version: mc_version.map(|s| s.to_string()),
            loader: loader.map(|s| s.to_string()),
            sort_by: "relevance".to_string(),
            page: 1,
            page_size: 8,
        };
        let res = search_with_client(client, &req, cf_api_key, None).await?;
        if res.items.is_empty() && !res.warnings.is_empty() {
            return Err(AppError::Other(res.warnings.join("；")));
        }
        let mut ranked: Vec<(u32, MarketProject)> = res
            .items
            .into_iter()
            .map(|p| (score_candidate_match(&target_tokens, &p), p))
            .filter(|(s, _)| *s >= 90)
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0));

        for (_, proj) in ranked.into_iter().take(3) {
            if let Some(best) = best_version(
                client,
                &proj.source,
                &proj.id,
                mc_version,
                loader,
                cf_api_key,
            )
            .await?
            {
                return Ok(Some((proj, best)));
            }
        }
    }
    Ok(None)
}

/// Recursively resolve all required (up to depth 3) & direct optional dependencies for a selected version file,
/// checking target preset / target mods folder / central library AND automatically cross-searching
/// Modrinth <-> CurseForge when a dependency isn't available on the parent's source!
pub async fn resolve_market_dependencies(
    scheduler: &DownloadScheduler,
    task: Option<&TaskHandle>,
    db: &Database,
    req: &ResolveDependenciesRequest,
    cf_api_key: Option<&str>,
) -> AppResult<DependencyPlan> {
    let client = scheduled_client(scheduler)?;
    let cancel = task.map(TaskHandle::cancel_flag).unwrap_or_default();
    let index = LocalInstallIndex::try_build(
        db,
        &req.target_kind,
        req.target_preset_id.as_deref(),
        req.target_mods_dir.as_deref(),
        req.loader.as_deref(),
    )?;

    let mc = req.mc_version.as_deref();
    let loader = req.loader.as_deref();
    if let Some(t) = task {
        t.wait_if_paused().await?;
    }
    let permit = scheduler.acquire_permit_cancellable(&cancel).await?;
    let root = pinned_version(
        &client,
        &req.source,
        &req.project_id,
        &req.version_id,
        cf_api_key,
    )
    .await?;
    drop(permit);
    if !compatible(&root, mc, loader) {
        return Err(AppError::InvalidInput(
            "所选版本与 Minecraft 或加载器不兼容".into(),
        ));
    }
    let mut queue = VecDeque::new();
    for dep in root.dependencies {
        queue.push_back((dep, 1u32, req.project_name.clone()));
    }
    let mut items: HashMap<(String, String), ResolvedDependencyItem> = HashMap::new();
    let mut pins = HashMap::new();
    while let Some((dep, depth, parent)) = queue.pop_front() {
        if let Some(t) = task {
            t.wait_if_paused().await?;
        }
        let _permit = scheduler.acquire_permit_cancellable(&cancel).await?;
        let mut src = dep.source;
        let mut pid = dep.project_id;
        let required = dep.dependency_type == "required";
        let pinned = if let Some(vid) = dep.version_id.as_deref() {
            let version = pinned_version(&client, &src, &pid, vid, cf_api_key).await?;
            pid = version.project_id.clone();
            Some(version)
        } else {
            None
        };
        if pid.is_empty() || (src == req.source && pid == root.project_id) {
            continue;
        }
        let key = (src.clone(), pid.clone());
        if let Some(old) = items.get(&key) {
            if old.dependency_type == "required" && !required {
                continue;
            }
            if old.dependency_type == dep.dependency_type {
                match (pins.get(&key), dep.version_id.as_ref()) {
                    (Some(a), Some(b)) if a != b => {
                        return Err(AppError::Other(format!(
                            "依赖 {pid} 有冲突的固定版本 {a} 和 {b}"
                        )))
                    }
                    (None, Some(_)) => {}
                    _ => continue,
                }
            }
        }
        pins.remove(&key);
        if let Some(vid) = dep.version_id {
            pins.insert(key.clone(), vid);
        }
        let mut name = dep.name;
        let mut slug = pid.clone();
        let mut icon = dep.icon_url;
        if src == "modrinth" && (name.is_empty() || name == pid || icon.is_none()) {
            let resp = client
                .get(format!("{MODRINTH_API}/project/{pid}"))
                .send()
                .await
                .map_err(network_error)?;
            let doc: Value = checked_response(resp, "Modrinth")
                .await?
                .json()
                .await
                .map_err(network_error)?;
            name = doc["title"].as_str().unwrap_or(&pid).to_owned();
            slug = doc["slug"].as_str().unwrap_or(&pid).to_owned();
            icon = doc["icon_url"].as_str().map(str::to_owned);
        }
        let mut page_url = Some(if src == "modrinth" {
            format!("https://modrinth.com/mod/{slug}")
        } else {
            format!("https://www.curseforge.com/projects/{pid}")
        });
        let (mut status, mut lib_mod) = index.check_candidates(&[&name, &slug]);
        if lib_mod.as_ref().is_some_and(|m| {
            mc.zip(m.mc_version.as_deref())
                .is_some_and(|(v, r)| analyzer::version_matches(v, r) == Some(false))
        }) {
            status = "missing";
            lib_mod = None;
        }
        let mut matched_ver = None;
        if let Some(version) = pinned {
            // A fuzzy local name is insufficient evidence for a version pin.
            status = "missing";
            lib_mod = None;
            if compatible(&version, mc, loader) && version.download_url.is_some() {
                matched_ver = Some(version);
            }
        } else if status == "missing" || (required && depth < 3) {
            matched_ver = best_version(&client, &src, &pid, mc, loader, cf_api_key).await?;
            if status == "missing" && matched_ver.is_none() {
                if let Some((proj, version)) =
                    cross_source_fallback(&client, &src, &name, &slug, mc, loader, cf_api_key)
                        .await?
                {
                    src = proj.source;
                    pid = proj.id;
                    slug = proj.slug;
                    icon = proj.icon_url;
                    page_url = Some(proj.page_url);
                    matched_ver = Some(version);
                }
            }
        }
        if status == "missing" && matched_ver.is_none() {
            status = "unavailable";
        }
        if required && depth < 3 {
            if let Some(v) = &matched_ver {
                for child in v
                    .dependencies
                    .iter()
                    .filter(|d| d.dependency_type == "required")
                {
                    queue.push_back((child.clone(), depth + 1, name.clone()));
                }
            }
        }
        items.insert(
            key,
            ResolvedDependencyItem {
                source: src,
                project_id: pid,
                slug,
                name,
                icon_url: icon,
                dependency_type: dep.dependency_type,
                status: status.to_owned(),
                depth,
                required_by: parent,
                matched_version_id: matched_ver.as_ref().map(|v| v.version_id.clone()),
                matched_version_number: matched_ver.as_ref().map(|v| v.version_number.clone()),
                matched_file_name: matched_ver.as_ref().map(|v| v.file_name.clone()),
                matched_download_url: matched_ver.as_ref().and_then(|v| v.download_url.clone()),
                matched_file_size: matched_ver.as_ref().map_or(0, |v| v.file_size),
                local_mod_hash: lib_mod.map(|m| m.hash),
                page_url,
            },
        );
    }
    let mut resolved_items: Vec<_> = items.into_values().collect();
    resolved_items.sort_by(|a, b| {
        let type_ord = |t: &str| if t == "required" { 0 } else { 1 };
        let status_ord = |s: &str| match s {
            "missing" => 0,
            "in_library" => 1,
            "unavailable" => 2,
            _ => 3,
        };
        type_ord(&a.dependency_type)
            .cmp(&type_ord(&b.dependency_type))
            .then_with(|| status_ord(&a.status).cmp(&status_ord(&b.status)))
            .then_with(|| a.depth.cmp(&b.depth))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(summarize_plan(resolved_items))
}

/// Automatically search BOTH Modrinth and CurseForge (with canonical library aliases & scoring)
/// for a missing dependency `mod_id`, verifying a compatible version actually exists!
pub async fn search_and_resolve_by_mod_id(
    scheduler: &DownloadScheduler,
    mod_id: &str,
    required_by: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    index: &LocalInstallIndex,
    cf_api_key: Option<&str>,
) -> Option<ResolvedDependencyItem> {
    match try_search_by_mod_id(
        scheduler,
        None,
        mod_id,
        required_by,
        mc_version,
        loader,
        index,
        cf_api_key,
    )
    .await
    {
        Ok(item) => item,
        Err(err) => {
            eprintln!("解析 {mod_id} 失败：{err}");
            None
        }
    }
}

pub(crate) async fn try_search_by_mod_id(
    scheduler: &DownloadScheduler,
    task: Option<&TaskHandle>,
    mod_id: &str,
    required_by: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    index: &LocalInstallIndex,
    cf_api_key: Option<&str>,
) -> AppResult<Option<ResolvedDependencyItem>> {
    if index.has_id(mod_id) {
        return Ok(None);
    }
    if let Some(lm) = index
        .library_by_token
        .get(&identity(mod_id))
        .filter(|m| {
            provides_id(m, mod_id)
                && !mc_version
                    .zip(m.mc_version.as_deref())
                    .is_some_and(|(v, r)| analyzer::version_matches(v, r) == Some(false))
        })
        .map(|m| m.as_ref().clone())
    {
        return Ok(Some(ResolvedDependencyItem {
            source: "library".to_string(),
            project_id: lm.mod_id.clone(),
            slug: mod_id.to_owned(),
            name: lm.name.clone(),
            icon_url: None,
            dependency_type: "required".to_string(),
            status: "in_library".to_string(),
            depth: 1,
            required_by: required_by.to_string(),
            matched_version_id: None,
            matched_version_number: Some(lm.version),
            matched_file_name: Some(lm.default_file_name),
            matched_download_url: None,
            matched_file_size: lm.file_size,
            local_mod_hash: Some(lm.hash),
            page_url: lm.homepage,
        }));
    }

    let client = scheduled_client(scheduler)?;
    let cancel = task.map(TaskHandle::cancel_flag).unwrap_or_default();
    let target_tokens: HashSet<String> = expand_equivalence_tokens(mod_id).into_iter().collect();
    let mut queries = canonical_search_queries(mod_id);
    let is_forge_family = matches!(
        loader.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("neoforge" | "forge")
    );
    let is_fabric_api_dep = matches!(mod_id, "fabric" | "fabric-api" | "fabric_api")
        || analyzer::fabric_component(mod_id);
    if is_fabric_api_dep {
        queries.insert(
            0,
            if is_forge_family {
                "forgified-fabric-api".into()
            } else {
                "fabric-api".into()
            },
        );
    }
    if matches!(mod_id, "geckolib3" | "geckolib4") {
        queries.push("geckolib".into());
    }
    let mut warnings = Vec::new();
    let has_cf = cf_api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some();

    let mut ranked_candidates: Vec<(u32, MarketProject)> = Vec::new();
    let mut seen_proj: HashSet<String> = HashSet::new();

    for q in queries.into_iter().take(2) {
        // First try with MC version + loader, then broaden to loader-only if empty
        for use_mc in [true, false] {
            if let Some(t) = task {
                t.wait_if_paused().await?;
            }
            let req = MarketSearchRequest {
                query: q.clone(),
                source: if has_cf {
                    "all".to_string()
                } else {
                    "modrinth".to_string()
                },
                project_type: "mod".to_string(),
                mc_version: if use_mc {
                    mc_version.map(|s| s.to_string())
                } else {
                    None
                },
                loader: loader.map(|s| s.to_string()),
                sort_by: "relevance".to_string(),
                page: 1,
                page_size: 10,
            };
            {
                let _permit = scheduler.acquire_permit_cancellable(&cancel).await?;
                let search_res = search_with_client(&client, &req, cf_api_key, None).await?;
                warnings.extend(search_res.warnings);
                for proj in search_res.items {
                    let key = format!("{}:{}", proj.source, proj.id);
                    if !seen_proj.insert(key) {
                        continue;
                    }
                    let sc = score_candidate_match(&target_tokens, &proj);
                    if sc >= 90
                        || (is_fabric_api_dep
                            && (proj.slug == "fabric-api"
                                || (is_forge_family && proj.slug == "forgified-fabric-api")))
                        || (matches!(mod_id, "geckolib3" | "geckolib4") && proj.slug == "geckolib")
                    {
                        ranked_candidates.push((sc, proj));
                    }
                }
            }
            if !ranked_candidates.is_empty() {
                break;
            }
        }
        if ranked_candidates.iter().any(|(s, _)| *s >= 100) {
            break;
        }
    }

    ranked_candidates.sort_by(|a, b| b.0.cmp(&a.0));

    // Try top matched candidates across BOTH sources until we find one with a real compatible downloadable file!
    let mut first_proj: Option<MarketProject> = None;
    for (_, proj) in ranked_candidates.into_iter().take(5) {
        if first_proj.is_none() {
            first_proj = Some(proj.clone());
        }
        if let Some(t) = task {
            t.wait_if_paused().await?;
        }
        let _permit = scheduler.acquire_permit_cancellable(&cancel).await?;
        if let Some(best_ver) = best_version(
            &client,
            &proj.source,
            &proj.id,
            mc_version,
            loader,
            cf_api_key,
        )
        .await?
        {
            if let Some(dl_url) = best_ver.download_url {
                return Ok(Some(ResolvedDependencyItem {
                    source: proj.source,
                    project_id: proj.id,
                    slug: mod_id.to_owned(),
                    name: proj.name,
                    icon_url: proj.icon_url,
                    dependency_type: "required".to_string(),
                    status: "missing".to_string(),
                    depth: 1,
                    required_by: required_by.to_string(),
                    matched_version_id: Some(best_ver.version_id),
                    matched_version_number: Some(best_ver.version_number),
                    matched_file_name: Some(best_ver.file_name),
                    matched_download_url: Some(dl_url),
                    matched_file_size: best_ver.file_size,
                    local_mod_hash: None,
                    page_url: Some(proj.page_url),
                }));
            }
        }
    }

    // If matched a project but no compatible build for this MC version, return it as `unavailable` with direct link
    if !warnings.is_empty() {
        return Err(AppError::Other(warnings.join("；")));
    }
    Ok(first_proj.map(|proj| ResolvedDependencyItem {
        source: proj.source,
        project_id: proj.id,
        slug: mod_id.to_owned(),
        name: proj.name,
        icon_url: proj.icon_url,
        dependency_type: "required".to_string(),
        status: "unavailable".to_string(),
        depth: 1,
        required_by: required_by.to_string(),
        matched_version_id: None,
        matched_version_number: None,
        matched_file_name: None,
        matched_download_url: None,
        matched_file_size: 0,
        local_mod_hash: None,
        page_url: Some(proj.page_url),
    }))
}

/// Analyze an existing local preset for all missing dependencies and resolve them across BOTH sources + library!
#[cfg(test)]
pub async fn resolve_missing_preset_dependencies(
    db: &Database,
    preset_id: &str,
    cf_api_key: Option<&str>,
) -> AppResult<DependencyPlan> {
    resolve_missing_with_scheduler(
        &DownloadScheduler::new(Default::default()),
        db,
        preset_id,
        cf_api_key,
    )
    .await
}

pub async fn resolve_missing_with_scheduler(
    scheduler: &DownloadScheduler,
    db: &Database,
    preset_id: &str,
    cf_api_key: Option<&str>,
) -> AppResult<DependencyPlan> {
    let summary = db.get_preset_summary(preset_id)?;
    let mods = db.get_preset_mods(preset_id)?;
    let index =
        LocalInstallIndex::try_build(db, "preset", Some(preset_id), None, Some(&summary.loader))?;
    // Read structured dependencies directly. Localized issue text is for display.
    let mut missing = std::collections::BTreeMap::new();
    for item in mods.iter().filter(|m| m.enabled) {
        if item.mod_info.loader != ModLoader::Unknown
            && !analyzer::mod_compatible_with_target(
                &item.mod_info,
                &summary.loader,
                index.has_connector,
            )
        {
            continue;
        }
        for dep in &item.mod_info.dependencies {
            if !analyzer::dep_applies_to_target(
                &item.mod_info,
                dep,
                &summary.loader,
                index.has_connector,
            ) {
                continue;
            }
            let id = dep.mod_id.trim().to_ascii_lowercase();
            if dep.kind == "depends"
                && dep.mandatory
                && !id.is_empty()
                && !is_builtin_mod_id(&id)
                && !index.has_id(&id)
            {
                missing
                    .entry(id)
                    .or_insert_with(Vec::new)
                    .push(item.mod_info.name.as_str());
            }
        }
    }
    let missing_entries: Vec<_> = missing
        .into_iter()
        .map(|(id, names)| (id, names.join("、")))
        .collect();

    let mc_ver = if summary.mc_version.trim().is_empty() {
        None
    } else {
        Some(summary.mc_version.as_str())
    };
    let loader = if summary.loader.trim().is_empty() || summary.loader == "mixed" {
        None
    } else {
        Some(summary.loader.as_str())
    };

    let pending = stream::iter(missing_entries)
        .map(|(dep_id, req_by)| {
            let index = &index;
            async move {
                let result = try_search_by_mod_id(
                    scheduler, None, &dep_id, &req_by, mc_ver, loader, index, cf_api_key,
                )
                .await;
                (dep_id, req_by, result)
            }
        })
        .buffered(4);
    futures_util::pin_mut!(pending);
    let mut items = Vec::new();
    while let Some((dep_id, req_by, result)) = pending.next().await {
        if let Some(resolved) = result? {
            items.push(resolved);
        } else {
            items.push(ResolvedDependencyItem {
                source: "modrinth".to_string(),
                project_id: dep_id.clone(),
                slug: dep_id.clone(),
                name: dep_id,
                icon_url: None,
                dependency_type: "required".to_string(),
                status: "unavailable".to_string(),
                depth: 1,
                required_by: req_by,
                matched_version_id: None,
                matched_version_number: None,
                matched_file_name: None,
                matched_download_url: None,
                matched_file_size: 0,
                local_mod_hash: None,
                page_url: None,
            });
        }
    }

    Ok(summarize_plan(items))
}

pub fn materialize_reused_library_mod(
    db: &Database,
    storage: &CasStorage,
    hash: &str,
    target_kind: &str,
    target_preset_id: Option<&str>,
    target_mods_dir: Option<&str>,
) -> AppResult<Option<String>> {
    let info = reuse_checked(
        db,
        storage,
        hash,
        target_kind,
        target_preset_id,
        target_mods_dir,
        None,
        None,
    )?;
    Ok(Some(info.default_file_name))
}

pub(crate) fn reuse_checked(
    db: &Database,
    storage: &CasStorage,
    hash: &str,
    kind: &str,
    pid: Option<&str>,
    mods: Option<&str>,
    id: Option<&str>,
    loader: Option<&str>,
) -> AppResult<ModInfo> {
    marketplace::validate_target(kind, pid, mods)?;
    let info = check_reuse(db, storage, hash, id, loader)?;
    if kind == "preset" {
        db.add_mod_to_preset(pid.unwrap_or_default(), hash, &info.default_file_name, true)?;
    } else if kind == "version" {
        storage.materialize_blob(
            hash,
            &marketplace::valid_dir(mods)?.join(&info.default_file_name),
        )?;
    }
    Ok(info)
}

pub(crate) fn check_reuse(
    db: &Database,
    storage: &CasStorage,
    hash: &str,
    id: Option<&str>,
    loader: Option<&str>,
) -> AppResult<ModInfo> {
    let info = db
        .get_all_mods()?
        .into_iter()
        .find(|m| m.hash == hash)
        .ok_or_else(|| AppError::NotFound(format!("仓库中没有 {hash}")))?;
    marketplace::validate_filename(&info.default_file_name)?;
    let path = storage.blob_path(hash)?;
    if !path.is_file() {
        return Err(AppError::NotFound(format!("缺少仓库文件 {hash}")));
    }
    if loader.is_some() && !loader_matches_mod(&info, loader, false) {
        return Err(AppError::InvalidInput("仓库模组加载器不匹配".into()));
    }
    if let Some(id) = id {
        let parsed = parse_mod_from_file(&path, hash.to_owned(), path.metadata()?.len());
        if !provides_id(&parsed.info, id) || !loader_matches_mod(&parsed.info, loader, false) {
            return Err(AppError::InvalidInput(format!(
                "仓库文件未提供兼容依赖 {id}"
            )));
        }
    }
    Ok(info)
}

fn summarize_plan(items: Vec<ResolvedDependencyItem>) -> DependencyPlan {
    let mut total_required = 0;
    let mut already_installed = 0;
    let mut reusable_from_library = 0;
    let mut to_download = 0;
    let mut unavailable = 0;
    let mut download_bytes = 0u64;

    for item in &items {
        if item.dependency_type == "required" {
            total_required += 1;
            match item.status.as_str() {
                "installed" => already_installed += 1,
                "in_library" => reusable_from_library += 1,
                "missing" => {
                    to_download += 1;
                    download_bytes += item.matched_file_size;
                }
                _ => unavailable += 1,
            }
        }
    }

    DependencyPlan {
        items,
        total_required,
        already_installed,
        reusable_from_library,
        to_download,
        unavailable,
        download_bytes,
    }
}
