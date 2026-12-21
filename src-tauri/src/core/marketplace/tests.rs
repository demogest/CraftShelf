use super::detect_market_incompatibilities;
use super::install::installable_dependency;
use super::versions::{curseforge_version_files, modrinth_version_files};
use serde_json::json;
use std::collections::{HashMap, HashSet};

#[test]
fn modrinth_keeps_incompatible_metadata_and_version_pins() {
    let tokens = HashSet::from(["old_mod".into()]);
    let files = modrinth_version_files(
        "parent",
        &tokens,
        vec![
            json!({"id":"v1","files":[{"filename":"test.jar"}],"dependencies":[
                {"project_id":"abc","dependency_type":"incompatible","version_id":"bad"},
                {"project_id":"xyz","dependency_type":"embedded"},
                {"version_id":"pin","dependency_type":"required"}
            ]}),
        ],
        &HashMap::from([(
            "abc".into(),
            ("Old Mod".into(), "old-mod".into(), Some("icon".into())),
        )]),
    );
    let deps = &files[0].dependencies;
    assert_eq!(deps.len(), 2);
    assert_eq!(deps[0].dependency_type, "incompatible");
    assert_eq!(deps[0].project_id, "abc");
    assert_eq!(deps[0].version_id.as_deref(), Some("bad"));
    assert_eq!(deps[0].name, "Old Mod");
    assert_eq!(deps[0].icon_url.as_deref(), Some("icon"));
    assert!(deps[0].already_installed);
    assert_eq!(
        detect_market_incompatibilities(&HashSet::new(), &tokens, &files[0]).len(),
        1
    );
    assert!(!installable_dependency(&deps[0].dependency_type, false));
    assert_eq!(deps[1].version_id.as_deref(), Some("pin"));
}

#[test]
fn curseforge_relation_five_is_never_installable() {
    let files = curseforge_version_files(
        "1",
        &HashSet::new(),
        vec![json!({"id":44,"dependencies":[
            {"modId":20,"relationType":2},
            {"modId":30,"relationType":3},
            {"modId":40,"relationType":4},
            {"modId":50,"relationType":5}
        ]})],
        &HashMap::from([(50, ("Legacy".into(), "legacy".into(), Some("icon".into())))]),
    );
    let deps = &files[0].dependencies;
    assert_eq!(deps.len(), 3);
    assert_eq!(deps[2].project_id, "50");
    assert_eq!(deps[2].dependency_type, "incompatible");
    assert_eq!(deps[2].name, "Legacy");
    assert_eq!(deps[2].icon_url.as_deref(), Some("icon"));
    let install_ids = |selected| {
        deps.iter()
            .filter(|dep| installable_dependency(&dep.dependency_type, selected))
            .map(|dep| dep.project_id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(install_ids(false), ["30"]);
    assert_eq!(install_ids(true), ["20", "30"]);
}

#[test]
fn market_warnings_match_source_scoped_ids_or_installed_tokens_only() {
    let files = modrinth_version_files(
        "parent",
        &HashSet::new(),
        vec![json!({"id":"v1","files":[{}],"dependencies":[
            {"project_id":"one","dependency_type":"incompatible"},
            {"project_id":"two","dependency_type":"incompatible"},
            {"project_id":"three","dependency_type":"incompatible"},
            {"project_id":"four","dependency_type":"required"},
            {"project_id":"five","dependency_type":"optional"}
        ]})],
        &HashMap::from([("two".into(), ("Other-Mod".into(), "other".into(), None))]),
    );
    let projects = HashSet::from([
        ("modrinth".into(), "one".into()),
        ("curseforge".into(), "three".into()),
    ]);
    let tokens = HashSet::from(["other_mod".into(), "four".into(), "five".into()]);
    let warnings = detect_market_incompatibilities(&projects, &tokens, &files[0]);
    assert_eq!(
        warnings
            .iter()
            .map(|d| d.project_id.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert!(
        detect_market_incompatibilities(&HashSet::new(), &HashSet::new(), &files[0]).is_empty()
    );
}
