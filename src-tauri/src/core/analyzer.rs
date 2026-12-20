use crate::core::dep_resolver::exact_manifest_aliases;
use crate::models::{ModDependency, ModInfo, ModLoader, PresetIssue, PresetModItem};
use std::collections::HashMap;

const BUILTIN_DEP_IDS: &[&str] = &[
    "minecraft",
    "java",
    "fabricloader",
    "fabric-loader",
    "mixinextras",
    "com_llamalad7_mixinextras",
    "forge",
    "neoforge",
    "quilt_loader",
    "quilt_base",
    "fmlcore",
    "lowcodeloader",
    "mclanguage",
    "javafml",
];

pub(crate) fn runtime_id(id: &str) -> bool {
    BUILTIN_DEP_IDS.contains(&id.trim().to_ascii_lowercase().as_str())
}

// Only known Fabric API components get the aggregate fallback. Prefer an actual
// nested declaration, which may also carry a more precise component version.
pub(crate) fn fabric_component(id: &str) -> bool {
    matches!(
        id,
        "fabric"
            | "fabric-api-base"
            | "fabric-api-lookup-api-v1"
            | "fabric-biome-api-v1"
            | "fabric-block-api-v1"
            | "fabric-block-view-api-v2"
            | "fabric-command-api-v1"
            | "fabric-command-api-v2"
            | "fabric-commands-v0"
            | "fabric-content-registries-v0"
            | "fabric-convention-tags-v1"
            | "fabric-convention-tags-v2"
            | "fabric-crash-report-info-v1"
            | "fabric-data-attachment-api-v1"
            | "fabric-data-generation-api-v1"
            | "fabric-dimensions-v1"
            | "fabric-entity-events-v1"
            | "fabric-events-interaction-v0"
            | "fabric-game-rule-api-v1"
            | "fabric-item-api-v1"
            | "fabric-item-group-api-v1"
            | "fabric-key-binding-api-v1"
            | "fabric-lifecycle-events-v1"
            | "fabric-loot-api-v2"
            | "fabric-loot-api-v3"
            | "fabric-message-api-v1"
            | "fabric-model-loading-api-v1"
            | "fabric-networking-api-v1"
            | "fabric-object-builder-api-v1"
            | "fabric-particles-v1"
            | "fabric-recipe-api-v1"
            | "fabric-registry-sync-v0"
            | "fabric-renderer-api-v1"
            | "fabric-renderer-indigo"
            | "fabric-rendering-v1"
            | "fabric-rendering-fluids-v1"
            | "fabric-resource-conditions-api-v1"
            | "fabric-resource-loader-v0"
            | "fabric-screen-api-v1"
            | "fabric-screen-handler-api-v1"
            | "fabric-sound-api-v1"
            | "fabric-transfer-api-v1"
            | "fabric-transitive-access-wideners-v1"
    )
}

pub(crate) fn is_sinytra_connector(info: &ModInfo) -> bool {
    let id = info.mod_id.trim();
    id.eq_ignore_ascii_case("connector")
        || id.eq_ignore_ascii_case("connectormod")
        || id.eq_ignore_ascii_case("sinytra_connector")
        || info.dependencies.iter().any(|d| {
            d.kind == "provides"
                && (d.mod_id.eq_ignore_ascii_case("connector")
                    || d.mod_id.eq_ignore_ascii_case("connectormod")
                    || d.mod_id.eq_ignore_ascii_case("sinytra_connector"))
        })
}

pub(crate) fn allows_fabric_bridge(target: &str, has_connector: bool) -> bool {
    has_connector
        && matches!(
            target.trim().to_ascii_lowercase().as_str(),
            "neoforge" | "forge"
        )
}

pub(crate) fn mod_compatible_with_target(
    info: &ModInfo,
    target: &str,
    has_connector: bool,
) -> bool {
    let loaders = info.all_loaders();
    if loaders.is_empty() {
        return false;
    }
    let target = target.trim().to_ascii_lowercase();
    if matches!(target.as_str(), "" | "mixed" | "all") {
        return true;
    }
    loaders.iter().any(|l| l.as_str() == target)
        || (allows_fabric_bridge(&target, has_connector)
            && loaders.iter().any(|l| *l == ModLoader::Fabric))
}

pub(crate) fn effective_loader_for_target<'a>(
    info: &'a ModInfo,
    target: &str,
    has_connector: bool,
) -> Option<&'a str> {
    let target = target.trim().to_ascii_lowercase();
    if matches!(target.as_str(), "" | "mixed" | "all") {
        return (info.loader != ModLoader::Unknown).then_some(info.loader.as_str());
    }
    if info.loader.as_str() == target {
        return Some(info.loader.as_str());
    }
    if let Some(found) = info.supported_loaders.iter().find(|l| l.as_str() == target) {
        return Some(found.as_str());
    }
    if allows_fabric_bridge(&target, has_connector) && info.supports_loader("fabric") {
        return Some("fabric");
    }
    None
}

pub(crate) fn dep_applies_to_target(
    info: &ModInfo,
    dep: &ModDependency,
    target: &str,
    has_connector: bool,
) -> bool {
    match dep.loader.as_deref() {
        None => true,
        Some(dep_loader) => effective_loader_for_target(info, target, has_connector)
            .is_some_and(|effective| dep_loader.eq_ignore_ascii_case(effective)),
    }
}

pub(crate) fn fabric_api_satisfied<F: Fn(&str) -> bool>(has_key: F) -> bool {
    has_key("fabric-api") || has_key("fabric_api") || has_key("fabric")
}

#[derive(PartialOrd, Ord, PartialEq, Eq)]
enum Identifier<'a> {
    Number(u64),
    Text(&'a str),
}

#[derive(PartialOrd, Ord, PartialEq, Eq)]
struct Version<'a> {
    numbers: [u64; 4],
    release: bool,
    pre: Vec<Identifier<'a>>,
}

fn version(raw: &str) -> Option<Version<'_>> {
    let raw = raw.trim().trim_start_matches('v').split('+').next()?;
    let (core, pre) = raw.split_once('-').unwrap_or((raw, ""));
    let mut numbers = [0; 4];
    for (i, n) in core.split('.').enumerate() {
        *numbers.get_mut(i)? = n.parse().ok()?;
    }
    let identifiers = pre
        .split_terminator('.')
        .map(|s| {
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return None;
            }
            Some(
                s.parse()
                    .map(Identifier::Number)
                    .unwrap_or(Identifier::Text(s)),
            )
        })
        .collect::<Option<_>>()?;
    Some(Version {
        numbers,
        release: pre.is_empty(),
        pre: identifiers,
    })
}

fn matches_maven_interval(v: &Version<'_>, interval: &str) -> Option<bool> {
    let interval = interval.trim();
    if !(interval.starts_with(['[', '(']) && interval.ends_with([']', ')'])) {
        return None;
    }
    let bounds = &interval[1..interval.len() - 1];
    let Some((lo, hi)) = bounds.split_once(',') else {
        if !(interval.starts_with('[') && interval.ends_with(']')) {
            return None;
        }
        return Some(v == &version(bounds)?);
    };
    let above = lo.trim().is_empty()
        || if interval.starts_with('[') {
            v >= &version(lo)?
        } else {
            v > &version(lo)?
        };
    let below = hi.trim().is_empty()
        || if interval.ends_with(']') {
            v <= &version(hi)?
        } else {
            v < &version(hi)?
        };
    Some(above && below)
}

fn matches_maven_range_set(v: &Version<'_>, spec: &str) -> Option<bool> {
    let mut rest = spec.trim();
    if rest.is_empty() {
        return None;
    }
    let mut matched = false;
    let mut had_unknown = false;
    loop {
        rest = rest.trim_start();
        if !rest.starts_with(['[', '(']) {
            return None;
        }
        let close = rest[1..].find([']', ')'])? + 1;
        let interval = &rest[..=close];
        match matches_maven_interval(v, interval) {
            Some(true) => matched = true,
            Some(false) => {}
            None => had_unknown = true,
        }
        rest = rest[close + 1..].trim_start();
        if rest.is_empty() {
            break;
        }
        rest = rest.strip_prefix(',')?;
    }
    if matched {
        Some(true)
    } else if had_unknown {
        None
    } else {
        Some(false)
    }
}

fn is_maven_soft_version(range: &str) -> bool {
    let r = range.trim();
    !r.is_empty()
        && !r.contains(['[', ']', '(', ')', ',', '>', '<', '=', '^', '~', '*', '|'])
        && !r.contains(char::is_whitespace)
        && !r.ends_with(".x")
        && !r.ends_with(".X")
        && !matches!(r, "x" | "X")
}

fn matches_clause(v: &Version<'_>, clause: &str) -> Option<bool> {
    let clause = clause.trim();
    if clause.starts_with(['[', '(']) && clause.ends_with([']', ')']) {
        return matches_maven_range_set(v, clause);
    }
    let mut matched = false;
    for term in clause.split_whitespace() {
        if matches!(term, "*" | "x" | "X") {
            matched = true;
            continue;
        }
        let raw = term.trim_start_matches(['>', '<', '=', '^', '~']);
        let op = &term[..term.len() - raw.len()];
        let wildcard = raw
            .strip_suffix(".*")
            .or_else(|| raw.strip_suffix(".x"))
            .or_else(|| raw.strip_suffix(".X"));
        let base = version(wildcard.unwrap_or(raw))?;
        let ok = match op {
            ">=" => v >= &base,
            ">" => v > &base,
            "<=" => v <= &base,
            "<" => v < &base,
            "" | "=" if wildcard.is_some() => {
                let n = wildcard?.split('.').count();
                v.numbers.get(..n)? == base.numbers.get(..n)?
            }
            "=" | "" => v == &base,
            "^" | "~" => {
                let count = raw.split(['-', '+']).next()?.split('.').count();
                let prefix = if op == "~" {
                    count.min(2)
                } else {
                    base.numbers
                        .iter()
                        .position(|n| *n != 0)
                        .map(|i| i + 1)
                        .unwrap_or(count)
                };
                v >= &base && v.numbers[..prefix] == base.numbers[..prefix]
            }
            _ => return None,
        };
        if !ok {
            return Some(false);
        }
        matched = true;
    }
    matched.then_some(true)
}

pub(crate) fn version_matches(actual: &str, range: &str) -> Option<bool> {
    let v = version(actual)?;
    let mut result = Some(false);
    for clause in range.split("||") {
        match matches_clause(&v, clause) {
            Some(true) => return Some(true),
            None => result = None,
            _ => {}
        }
    }
    result
}

pub(crate) fn version_matches_for_loader(
    actual: &str,
    range: &str,
    loader: Option<&str>,
) -> Option<bool> {
    let uses_maven_range = loader
        .is_some_and(|l| l.eq_ignore_ascii_case("forge") || l.eq_ignore_ascii_case("neoforge"));
    if uses_maven_range && is_maven_soft_version(range) {
        // In Apache Maven VersionRange (used by Forge/NeoForge mods.toml), a bare version
        // without brackets (e.g. "4.8.2") is a soft/recommended requirement that accepts any version.
        return Some(true);
    }
    version_matches(actual, range)
}

pub fn analyze_preset(preset_loader: &str, mods: &[PresetModItem]) -> Vec<PresetIssue> {
    let mut issues = Vec::new();
    let enabled_mods: Vec<&PresetModItem> = mods.iter().filter(|m| m.enabled).collect();

    // 1. Detect duplicate modId among enabled mods
    let mut by_mod_id: HashMap<String, Vec<&PresetModItem>> = HashMap::new();
    for item in &enabled_mods {
        let key = item.mod_info.mod_id.to_lowercase();
        if !key.is_empty() && item.mod_info.loader != ModLoader::Unknown {
            by_mod_id.entry(key).or_default().push(item);
        }
    }
    for (mod_id, group) in &by_mod_id {
        if group.len() > 1 {
            let names: Vec<String> = group
                .iter()
                .map(|m| format!("{} ({})", m.mod_info.name, m.mod_info.version))
                .collect();
            issues.push(PresetIssue {
                severity: "error".to_string(),
                kind: "duplicate_mod_id".to_string(),
                message: format!("检测到重复模组 ID `{mod_id}`：{}", names.join(" / ")),
                mod_hashes: group.iter().map(|m| m.mod_hash.clone()).collect(),
            });
        }
    }

    let has_connector = enabled_mods
        .iter()
        .any(|m| is_sinytra_connector(&m.mod_info));

    // 2. Detect loader mismatch with preset loader
    let mut mismatched = Vec::new();
    for item in &enabled_mods {
        if item.mod_info.loader != ModLoader::Unknown
            && !mod_compatible_with_target(&item.mod_info, preset_loader, has_connector)
        {
            mismatched.push(item);
        }
    }
    if !mismatched.is_empty() {
        let names: Vec<String> = mismatched
            .iter()
            .map(|m| format!("{} [{}]", m.mod_info.name, m.mod_info.loader.as_str()))
            .collect();
        issues.push(PresetIssue {
            severity: "warning".to_string(),
            kind: "loader_mismatch".to_string(),
            message: format!(
                "以下已启用模组加载器与预设 ({preset_loader}) 可能不兼容：{}",
                names.join("、")
            ),
            mod_hashes: mismatched.iter().map(|m| m.mod_hash.clone()).collect(),
        });
    }

    // 3. Detect missing mandatory dependencies among enabled mods
    let mut providers: HashMap<String, Vec<(&str, &str)>> = HashMap::new();
    for m in &enabled_mods {
        let info = &m.mod_info;
        if info.loader == ModLoader::Unknown
            || !mod_compatible_with_target(info, preset_loader, has_connector)
        {
            continue;
        }
        providers
            .entry(info.mod_id.to_ascii_lowercase())
            .or_default()
            .push((&info.version, &m.mod_hash));
        for dep in info.dependencies.iter().filter(|d| {
            d.kind == "provides" && dep_applies_to_target(info, d, preset_loader, has_connector)
        }) {
            providers
                .entry(dep.mod_id.to_ascii_lowercase())
                .or_default()
                .push((&dep.version_range, &m.mod_hash));
        }
    }
    let mut missing_map: HashMap<String, Vec<(String, String)>> = HashMap::new();

    for item in &enabled_mods {
        if item.mod_info.loader != ModLoader::Unknown
            && !mod_compatible_with_target(&item.mod_info, preset_loader, has_connector)
        {
            continue;
        }
        for dep in &item.mod_info.dependencies {
            if !dep.mandatory
                || dep.kind != "depends"
                || !dep_applies_to_target(&item.mod_info, dep, preset_loader, has_connector)
            {
                continue;
            }
            let dep_lower = dep.mod_id.to_lowercase();
            if dep_lower.is_empty() || runtime_id(&dep_lower) {
                continue;
            }
            let found = providers.get(&dep_lower).or_else(|| {
                exact_manifest_aliases(&dep_lower)
                    .into_iter()
                    .find_map(|alias| providers.get(&alias))
            });
            let dep_loader = dep.loader.as_deref().or_else(|| {
                effective_loader_for_target(&item.mod_info, preset_loader, has_connector)
            });
            if let Some(found) = found {
                if found.iter().all(|(v, _)| {
                    version_matches_for_loader(v, &dep.version_range, dep_loader) == Some(false)
                }) {
                    let versions = found.iter().map(|p| p.0).collect::<Vec<_>>().join(" / ");
                    issues.push(PresetIssue {
                        severity: "error".into(),
                        kind: "version_conflict".into(),
                        message: format!(
                            "{} 需要依赖 `{}` 版本 {}，当前版本为 {}",
                            item.mod_info.name, dep.mod_id, dep.version_range, versions
                        ),
                        mod_hashes: std::iter::once(item.mod_hash.clone())
                            .chain(found.iter().map(|p| p.1.to_owned()))
                            .collect(),
                    });
                }
            } else if !(fabric_component(&dep_lower)
                && fabric_api_satisfied(|k| providers.contains_key(k)))
            {
                missing_map
                    .entry(dep.mod_id.clone())
                    .or_default()
                    .push((item.mod_info.name.clone(), item.mod_hash.clone()));
            }
        }
    }

    let mut missing_keys: Vec<String> = missing_map.keys().cloned().collect();
    missing_keys.sort();
    for dep_id in missing_keys {
        if let Some(requirers) = missing_map.get(&dep_id) {
            let names: Vec<String> = requirers.iter().map(|(n, _)| n.clone()).collect();
            let hashes: Vec<String> = requirers.iter().map(|(_, h)| h.clone()).collect();
            issues.push(PresetIssue {
                severity: "warning".to_string(),
                kind: "missing_dependency".to_string(),
                message: format!(
                    "可能缺少前置依赖 `{dep_id}`（被 {} 需要）",
                    names.join("、")
                ),
                mod_hashes: hashes,
            });
        }
    }

    issues
}
