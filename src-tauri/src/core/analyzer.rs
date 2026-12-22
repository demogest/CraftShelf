use crate::core::dep_resolver::exact_manifest_aliases;
use crate::models::{ModDependency, ModInfo, ModLoader, PresetIssue, PresetModItem};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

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

#[derive(Debug, Clone)]
enum MavenItem {
    /// Leading-zero-stripped ASCII decimal digits (empty string represents 0).
    Int(String),
    /// Lowercased, alias-normalized qualifier token.
    Str(String),
    /// Nested item list introduced by `-` or digit/non-digit transitions.
    List(Vec<MavenItem>),
}

/// Apache Maven `ComparableVersion` qualifier ordering:
/// `alpha` < `beta` < `milestone` < `rc` < `snapshot` < `""` (release/ga/final) < `sp` < unknown (lexicographical).
fn maven_comparable_qualifier(q: &str) -> (u8, &str) {
    match q {
        "alpha" => (0, ""),
        "beta" => (1, ""),
        "milestone" => (2, ""),
        "rc" => (3, ""),
        "snapshot" => (4, ""),
        "" => (5, ""),
        "sp" => (6, ""),
        other => (7, other),
    }
}

impl MavenItem {
    fn zero() -> Self {
        Self::Int(String::new())
    }

    fn int(raw: &str) -> Self {
        Self::Int(raw.trim_start_matches('0').to_owned())
    }

    fn string(raw: &str, followed_by_digit: bool) -> Self {
        let expanded = if followed_by_digit && raw.len() == 1 {
            match raw {
                "a" => "alpha",
                "b" => "beta",
                "m" => "milestone",
                _ => raw,
            }
        } else {
            raw
        };
        let normalized = match expanded {
            "ga" | "final" | "release" => "",
            "cr" => "rc",
            other => other,
        };
        Self::Str(normalized.to_owned())
    }

    fn parse_token(is_digit: bool, raw: &str, followed_by_digit: bool) -> Self {
        if is_digit {
            Self::int(raw)
        } else {
            Self::string(raw, followed_by_digit)
        }
    }

    fn is_null(&self) -> bool {
        match self {
            Self::Int(digits) => digits.is_empty(),
            Self::Str(s) => maven_comparable_qualifier(s).0 == 5,
            Self::List(items) => items.is_empty(),
        }
    }

    fn cmp_item(&self, other: Option<&Self>) -> Ordering {
        match (self, other) {
            (Self::Int(a), None) => {
                if a.is_empty() {
                    Ordering::Equal
                } else {
                    Ordering::Greater
                }
            }
            (Self::Int(a), Some(Self::Int(b))) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
            (Self::Int(_), Some(Self::Str(_) | Self::List(_))) => Ordering::Greater,

            (Self::Str(a), None) => maven_comparable_qualifier(a).cmp(&(5, "")),
            (Self::Str(_), Some(Self::Int(_) | Self::List(_))) => Ordering::Less,
            (Self::Str(a), Some(Self::Str(b))) => {
                maven_comparable_qualifier(a).cmp(&maven_comparable_qualifier(b))
            }

            (Self::List(a), None) => {
                for item in a {
                    let ord = item.cmp_item(None);
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
                Ordering::Equal
            }
            (Self::List(_), Some(Self::Int(_))) => Ordering::Less,
            (Self::List(_), Some(Self::Str(_))) => Ordering::Greater,
            (Self::List(a), Some(Self::List(b))) => cmp_maven_lists(a, b),
        }
    }
}

fn cmp_maven_lists(a: &[MavenItem], b: &[MavenItem]) -> Ordering {
    let mut ia = a.iter();
    let mut ib = b.iter();
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (Some(l), r) => {
                let ord = l.cmp_item(r);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (None, Some(r)) => {
                let ord = r.cmp_item(None).reverse();
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn normalize_maven_list(items: &mut Vec<MavenItem>) {
    let mut i = items.len();
    while i > 0 {
        i -= 1;
        if items[i].is_null() {
            items.remove(i);
        } else if !matches!(items[i], MavenItem::List(_)) {
            break;
        }
    }
}

/// Apache Maven `ComparableVersion` used by Forge and NeoForge `DefaultArtifactVersion` / `VersionRange`.
#[derive(Debug, Clone)]
struct MavenVersion(Vec<MavenItem>);

impl MavenVersion {
    fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        // Reject unresolved placeholders or sentinel strings like "unknown" so missing
        // metadata never causes false-positive version conflicts.
        if trimmed.is_empty()
            || trimmed.contains("${")
            || !trimmed.bytes().any(|b| b.is_ascii_digit())
        {
            return None;
        }
        let lower = trimmed.to_lowercase();
        let mut stack: Vec<Vec<MavenItem>> = vec![Vec::new()];
        let mut is_digit = false;
        let mut start = 0usize;

        for (i, c) in lower.char_indices() {
            if c == '.' {
                let item = if i == start {
                    MavenItem::zero()
                } else {
                    MavenItem::parse_token(is_digit, &lower[start..i], false)
                };
                stack.last_mut().unwrap().push(item);
                start = i + 1;
            } else if c == '-' {
                let item = if i == start {
                    MavenItem::zero()
                } else {
                    MavenItem::parse_token(is_digit, &lower[start..i], false)
                };
                stack.last_mut().unwrap().push(item);
                start = i + 1;
                stack.push(Vec::new());
            } else if c.is_ascii_digit() {
                if !is_digit && i > start {
                    stack
                        .last_mut()
                        .unwrap()
                        .push(MavenItem::string(&lower[start..i], true));
                    start = i;
                    stack.push(Vec::new());
                }
                is_digit = true;
            } else {
                if is_digit && i > start {
                    stack
                        .last_mut()
                        .unwrap()
                        .push(MavenItem::int(&lower[start..i]));
                    start = i;
                    stack.push(Vec::new());
                }
                is_digit = false;
            }
        }
        if lower.len() > start {
            stack.last_mut().unwrap().push(MavenItem::parse_token(
                is_digit,
                &lower[start..],
                false,
            ));
        }

        while stack.len() > 1 {
            let mut child = stack.pop().unwrap();
            normalize_maven_list(&mut child);
            stack.last_mut().unwrap().push(MavenItem::List(child));
        }
        let mut root = stack.pop().unwrap();
        normalize_maven_list(&mut root);
        Some(Self(root))
    }
}

impl Ord for MavenVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp_maven_lists(&self.0, &other.0)
    }
}

impl PartialOrd for MavenVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for MavenVersion {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for MavenVersion {}

fn matches_maven_interval(v: &MavenVersion, interval: &str) -> Option<bool> {
    let interval = interval.trim();
    if !(interval.starts_with(['[', '(']) && interval.ends_with([']', ')'])) {
        return None;
    }
    let bounds = &interval[1..interval.len() - 1];
    let Some((lo, hi)) = bounds.split_once(',') else {
        if !(interval.starts_with('[') && interval.ends_with(']')) {
            return None;
        }
        return Some(v == &MavenVersion::parse(bounds)?);
    };
    let above = lo.trim().is_empty()
        || if interval.starts_with('[') {
            v >= &MavenVersion::parse(lo)?
        } else {
            v > &MavenVersion::parse(lo)?
        };
    let below = hi.trim().is_empty()
        || if interval.ends_with(']') {
            v <= &MavenVersion::parse(hi)?
        } else {
            v < &MavenVersion::parse(hi)?
        };
    Some(above && below)
}

fn matches_maven_range_set(actual: &str, spec: &str) -> Option<bool> {
    let v = MavenVersion::parse(actual)?;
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
        match matches_maven_interval(&v, interval) {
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

fn matches_clause(actual: &str, clause: &str) -> Option<bool> {
    let clause = clause.trim();
    if clause.starts_with(['[', '(']) && clause.ends_with([']', ')']) {
        return matches_maven_range_set(actual, clause);
    }
    let v = version(actual)?;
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
            ">=" => v >= base,
            ">" => v > base,
            "<=" => v <= base,
            "<" => v < base,
            "" | "=" if wildcard.is_some() => {
                let n = wildcard?.split('.').count();
                v.numbers.get(..n)? == base.numbers.get(..n)?
            }
            "=" | "" => v == base,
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
                v >= base && v.numbers[..prefix] == base.numbers[..prefix]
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
    let mut result = Some(false);
    for clause in range.split("||") {
        match matches_clause(actual, clause) {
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
    let mut providers: HashMap<String, Vec<(&str, &PresetModItem)>> = HashMap::new();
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
            .push((&info.version, m));
        for dep in info.dependencies.iter().filter(|d| {
            d.kind == "provides" && dep_applies_to_target(info, d, preset_loader, has_connector)
        }) {
            providers
                .entry(dep.mod_id.to_ascii_lowercase())
                .or_default()
                .push((&dep.version_range, m));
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
                            .chain(found.iter().map(|p| p.1.mod_hash.clone()))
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

    // 4. Check explicit incompatibilities against actual providers only. An aggregate
    // Fabric API jar alone isn't evidence that a particular component is present.
    let mut reported = HashSet::new();
    for item in &enabled_mods {
        let info = &item.mod_info;
        if info.loader != ModLoader::Unknown
            && !mod_compatible_with_target(info, preset_loader, has_connector)
        {
            continue;
        }
        for dep in &info.dependencies {
            let (severity, kind, relation) = match dep.kind.as_str() {
                "breaks" | "incompatible" => ("error", "mod_conflict", "声明不兼容"),
                "conflicts" | "discouraged" => ("warning", "mod_discouraged", "不建议同时使用"),
                _ => continue,
            };
            let id = dep.mod_id.trim();
            if id.is_empty()
                || runtime_id(id)
                || !dep_applies_to_target(info, dep, preset_loader, has_connector)
            {
                continue;
            }
            let range = dep.version_range.trim();
            let targets = exact_manifest_aliases(id)
                .into_iter()
                .filter_map(|alias| providers.get(&alias))
                .flatten();
            let dep_loader = dep
                .loader
                .as_deref()
                .or_else(|| effective_loader_for_target(info, preset_loader, has_connector));
            let uses_maven_range = dep_loader.is_some_and(|l| {
                l.eq_ignore_ascii_case("forge") || l.eq_ignore_ascii_case("neoforge")
            });
            for &(ver, target) in targets {
                let source_hash = item.mod_hash.as_str();
                let target_hash = target.mod_hash.as_str();
                // Bare Maven versions are exact here. The soft requirement rule
                // for positive dependencies would incorrectly match every version.
                let matched = if uses_maven_range && is_maven_soft_version(range) {
                    MavenVersion::parse(ver)
                        .zip(MavenVersion::parse(range))
                        .map(|(a, b)| a == b)
                } else {
                    version_matches(ver, range)
                };
                if source_hash == target_hash
                    || (!matches!(range, "" | "*") && matched != Some(true))
                {
                    continue;
                }
                let pair = (
                    source_hash.min(target_hash),
                    source_hash.max(target_hash),
                    kind,
                );
                if !reported.insert(pair) {
                    continue;
                }
                let constraint = if range.is_empty() { "*" } else { range };
                issues.push(PresetIssue {
                    severity: severity.into(),
                    kind: kind.into(),
                    message: format!(
                        "{} 与 {}（`{id}` {ver}）{relation}（约束：{constraint}）",
                        info.name, target.mod_info.name
                    ),
                    mod_hashes: vec![item.mod_hash.clone(), target.mod_hash.clone()],
                });
            }
        }
    }

    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, version: &str, loader: ModLoader) -> PresetModItem {
        let mut info =
            crate::core::mod_parser::parse_mod_from_bytes(&[], id.into(), "test.jar").info;
        info.mod_id = id.into();
        info.name = format!("Mod {id}");
        info.version = version.into();
        info.loader = loader;
        PresetModItem {
            preset_id: "test".into(),
            mod_hash: id.into(),
            file_name: format!("{id}.jar"),
            enabled: true,
            added_at: String::new(),
            mod_info: info,
        }
    }

    fn dep(id: &str, kind: &str, range: &str) -> ModDependency {
        ModDependency {
            mod_id: id.into(),
            kind: kind.into(),
            version_range: range.into(),
            mandatory: matches!(kind, "breaks" | "incompatible"),
            loader: None,
        }
    }

    #[test]
    fn fabric_breaks_only_flags_matching_enabled_versions() {
        let mut a = item("alpha", "1", ModLoader::Fabric);
        a.mod_info
            .dependencies
            .push(dep("beta", "breaks", ">=2 <3 || 4"));
        let mut mods = [a, item("beta", "2.5", ModLoader::Fabric)];
        let issues = analyze_preset("fabric", &mods);
        assert_eq!(issues.len(), 1);
        let issue = &issues[0];
        assert_eq!(issue.kind, "mod_conflict");
        assert_eq!(issue.severity, "error");
        assert_eq!(issue.mod_hashes, ["alpha", "beta"]);
        for part in ["Mod alpha", "Mod beta", "`beta`", "2.5", ">=2 <3 || 4"] {
            assert!(issue.message.contains(part));
        }
        mods[1].enabled = false;
        assert!(analyze_preset("fabric", &mods).is_empty());
        mods[1].enabled = true;
        for ver in ["3", "unparseable"] {
            mods[1].mod_info.version = ver.into();
            assert!(analyze_preset("fabric", &mods).is_empty());
        }
    }

    #[test]
    fn reciprocal_declarations_deduplicate_per_severity() {
        let mut a = item("a", "1", ModLoader::Fabric);
        let mut b = item("b", "2", ModLoader::Fabric);
        a.mod_info.dependencies = vec![dep("b", "breaks", "*"), dep("b", "conflicts", "*")];
        b.mod_info.dependencies = vec![dep("a", "breaks", "*"), dep("a", "conflicts", "*")];
        let issues = analyze_preset("fabric", &[b, a]);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].kind, "mod_conflict");
        assert_eq!(issues[1].kind, "mod_discouraged");
        assert_eq!(issues[1].severity, "warning");
    }

    #[test]
    fn neoforge_conflicts_use_exact_bare_versions_and_maven_intervals() {
        let mut a = item("a", "1", ModLoader::Neoforge);
        a.mod_info.dependencies = vec![
            dep("b", "incompatible", "1.0.0"),
            dep("b", "discouraged", "[1.0,2.0)"),
        ];
        let mut mods = [a, item("b", "1.5", ModLoader::Neoforge)];
        let issues = analyze_preset("neoforge", &mods);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, "mod_discouraged");
        assert_eq!(issues[0].severity, "warning");
        mods[1].mod_info.version = "2.0".into();
        assert!(analyze_preset("neoforge", &mods).is_empty());
        for (ver, range) in [("1.0.0", "1.0.0"), ("unknown", " "), ("unknown", "*")] {
            mods[1].mod_info.version = ver.into();
            mods[0].mod_info.dependencies[0].version_range = range.into();
            let issues = analyze_preset("neoforge", &mods);
            assert_eq!(issues[0].kind, "mod_conflict");
            assert_eq!(issues[0].severity, "error");
        }
    }

    #[test]
    fn conflicts_check_provided_versions_but_ignore_self_runtime_and_aggregate_fallback() {
        let mut a = item("a", "1", ModLoader::Fabric);
        a.mod_info.dependencies = vec![
            dep("lib-name", "provides", "2"),
            dep("lib-name", "breaks", "2"),
            dep("minecraft", "breaks", "*"),
            dep("fabric-api-base", "breaks", "*"),
        ];
        let mut mods = [a, item("fabric-api", "1", ModLoader::Fabric)];
        mods[1]
            .mod_info
            .dependencies
            .push(dep("minecraft", "provides", "1"));
        assert!(analyze_preset("fabric", &mods).is_empty());
        mods[1]
            .mod_info
            .dependencies
            .push(dep("lib_name", "provides", "2"));
        let issues = analyze_preset("fabric", &mods);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].mod_hashes, ["a", "fabric-api"]);
    }

    #[test]
    fn connector_uses_bridged_fabric_conflicts_but_prefers_native_manifest() {
        let mut a = item("a", "1", ModLoader::Fabric);
        let mut conflict = dep("b", "breaks", "*");
        conflict.loader = Some("fabric".into());
        a.mod_info.dependencies.push(conflict);
        let mut mods = [
            a,
            item("b", "1", ModLoader::Neoforge),
            item("connector", "1", ModLoader::Neoforge),
        ];
        let issues = analyze_preset("neoforge", &mods);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, "mod_conflict");
        let without = analyze_preset("neoforge", &mods[..2]);
        assert_eq!(without.len(), 1);
        assert_eq!(without[0].kind, "loader_mismatch");
        mods[0].mod_info.supported_loaders.push(ModLoader::Neoforge);
        assert!(analyze_preset("neoforge", &mods).is_empty());
    }

    #[test]
    fn forge_maven_ranges_match_build_multi_hyphen_and_loader_suffixes() {
        // Real-world Forge 1.20.1 cases that previously caused false-positive blocking conflicts.
        let mut applied_kubejs = item("applied_kubejs", "1.0.0", ModLoader::Forge);
        applied_kubejs.mod_info.dependencies.push(ModDependency {
            mod_id: "kubejs".into(),
            kind: "depends".into(),
            version_range: "[2001.6.5,)".into(),
            mandatory: true,
            loader: Some("forge".into()),
        });
        let mut extendedae_plus = item("extendedae_plus", "1.0.0", ModLoader::Forge);
        extendedae_plus.mod_info.dependencies.push(ModDependency {
            mod_id: "expatternprovider".into(),
            kind: "depends".into(),
            version_range: "[1.20-1.4.6-forge,)".into(),
            mandatory: true,
            loader: Some("forge".into()),
        });
        let mut kaleidoscope_liquor = item("kaleidoscope_world_liquor", "1.0.0", ModLoader::Forge);
        kaleidoscope_liquor
            .mod_info
            .dependencies
            .push(ModDependency {
                mod_id: "kaleidoscope_tavern".into(),
                kind: "depends".into(),
                version_range: "[1.2.0,)".into(),
                mandatory: true,
                loader: Some("forge".into()),
            });

        let mods = [
            applied_kubejs,
            item("kubejs", "2001.6.5-build.26", ModLoader::Forge),
            extendedae_plus,
            item("expatternprovider", "1.20-1.4.22-forge", ModLoader::Forge),
            kaleidoscope_liquor,
            item(
                "kaleidoscope_tavern",
                "1.2.0-forge+mc1.20.1",
                ModLoader::Forge,
            ),
        ];
        let issues = analyze_preset("forge", &mods);
        assert!(
            issues.is_empty(),
            "Maven-compatible Forge versions should not report version_conflict, got: {issues:?}"
        );
    }

    #[test]
    fn maven_comparable_version_ordering_and_boundaries() {
        // Unknown qualifiers sort after release in Maven ComparableVersion.
        assert_eq!(
            version_matches("2001.6.5-build.26", "[2001.6.5,)"),
            Some(true)
        );
        assert_eq!(
            version_matches("1.2.0-forge+mc1.20.1", "[1.2.0,)"),
            Some(true)
        );
        assert_eq!(
            version_matches("1.20-1.4.22-forge", "[1.20-1.4.6-forge,)"),
            Some(true)
        );
        assert_eq!(
            version_matches("1.20.1-2.3.4_5", "[1.20.1-2.3.4,)"),
            Some(true)
        );
        assert_eq!(
            version_matches("mc1.20.1-1.4.10", "[mc1.20.1-1.4.2,)"),
            Some(true)
        );
        assert_eq!(version_matches("1.20.1.0.2", "[1.20.1.0.1,)"), Some(true));
        assert_eq!(version_matches("1.2.0-sp1", "(1.2.0,)"), Some(true));
        assert_eq!(version_matches("1.2.0-ga", "[1.2.0]"), Some(true));
        assert_eq!(version_matches("1.2.0-FINAL", "[1.2.0]"), Some(true));
        assert_eq!(version_matches("1.2.0-release", "[1.2.0]"), Some(true));
        assert_eq!(version_matches("1.2.0-a2", "[1.2.0-alpha-1,)"), Some(true));
        assert_eq!(version_matches("1.2.0-cr1", "[1.2.0-rc-1]"), Some(true));

        // Known Maven pre-release qualifiers still sort before release.
        for pre in [
            "1.2.0-alpha.1",
            "1.2.0-beta.2",
            "1.2.0-m1",
            "1.2.0-rc.1",
            "1.2.0-SNAPSHOT",
        ] {
            assert_eq!(
                version_matches(pre, "[1.2.0,)"),
                Some(false),
                "expected Maven pre-release {pre} < 1.2.0"
            );
        }
        assert_eq!(
            version_matches("2001.6.4-build.99", "[2001.6.5,)"),
            Some(false)
        );
        assert_eq!(
            version_matches("1.20-1.4.5-forge", "[1.20-1.4.6-forge,)"),
            Some(false)
        );
        assert_eq!(version_matches("1.21.0", "[1.20.1,1.21)"), Some(false));

        // Unknown / placeholder versions must not trigger false-positive conflicts.
        assert_eq!(version_matches("unknown", "[1.2.0,)"), None);
        assert_eq!(version_matches("${file.jarVersion}", "[1.2.0,)"), None);

        // Fabric SemVer comparisons preserve SemVer pre-release semantics.
        assert_eq!(version_matches("1.2.0-beta.1", ">=1.2.0"), Some(false));
        assert_eq!(version_matches("1.2.0-forge", ">=1.2.0"), Some(false));
    }
}
