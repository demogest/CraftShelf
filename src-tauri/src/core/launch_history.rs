//! A successful launch replaces only its own baseline (preset:<id> or version:<id>).
use super::{fs_safety::safe_join, storage::CasStorage};
use crate::{db::Database, error::AppResult, models::PresetModItem};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Read, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LaunchModEntry {
    pub mod_hash: String,
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub file_name: String,
    pub enabled: bool,
}

impl From<&PresetModItem> for LaunchModEntry {
    fn from(item: &PresetModItem) -> Self {
        Self {
            mod_hash: item.mod_hash.clone(),
            mod_id: item.mod_info.mod_id.clone(),
            name: item.mod_info.name.clone(),
            version: item.mod_info.version.clone(),
            file_name: item.file_name.clone(),
            enabled: item.enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigDigestEntry {
    pub rel_path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LastGoodLaunchRecord {
    pub scope_key: String,
    pub preset_id: Option<String>,
    pub version_id: Option<String>,
    pub recorded_at: String,
    pub snapshot_id: Option<String>,
    pub mods: Vec<LaunchModEntry>,
    pub config_digests: Vec<ConfigDigestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModChangeEntry {
    pub mod_id: String,
    pub name: String,
    pub old_version: Option<String>,
    pub new_version: Option<String>,
    pub old_hash: Option<String>,
    pub new_hash: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecentChangesSummary {
    pub last_good_at: String,
    pub added_mods: Vec<ModChangeEntry>,
    pub removed_mods: Vec<ModChangeEntry>,
    pub updated_mods: Vec<ModChangeEntry>,
    pub toggled_mods: Vec<ModChangeEntry>,
    pub changed_configs: Vec<String>,
    pub recommended_snapshot_id: Option<String>,
    pub recommended_snapshot_label: Option<String>,
}

pub fn compute_config_digests(instance_dir: &Path) -> Vec<ConfigDigestEntry> {
    const LIMIT: u64 = 2 * 1024 * 1024;
    let Ok(root) = safe_join(instance_dir, "config") else {
        return vec![];
    };
    let mut entries: Vec<_> = walkdir::WalkDir::new(root)
        .follow_root_links(false)
        .max_depth(16)
        .sort_by_file_name()
        .into_iter()
        .take(10_000)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| {
            let rel_path = entry
                .path()
                .strip_prefix(instance_dir)
                .ok()?
                .to_str()?
                .replace('\\', "/");
            let path = safe_join(instance_dir, &rel_path).ok()?;
            let meta = path.symlink_metadata().ok()?;
            if !meta.is_file() || meta.len() > LIMIT {
                return None;
            }
            // Keep reads bounded even when a running instance grows the file.
            let mut data = Vec::new();
            let size = fs::File::open(path)
                .ok()?
                .take(LIMIT + 1)
                .read_to_end(&mut data)
                .ok()? as u64;
            (size <= LIMIT).then(|| ConfigDigestEntry {
                rel_path,
                sha256: CasStorage::hash_bytes(&data),
                size,
            })
        })
        .take(500)
        .collect();
    entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    entries
}

pub fn record_successful_launch(
    db: &Database,
    scope_key: &str,
    preset_id: Option<String>,
    version_id: Option<String>,
    instance_dir: Option<&Path>,
    mods: &[PresetModItem],
    snapshot_id: Option<String>,
) -> AppResult<LastGoodLaunchRecord> {
    let record = LastGoodLaunchRecord {
        scope_key: scope_key.into(),
        preset_id,
        version_id,
        recorded_at: Utc::now().to_rfc3339(),
        snapshot_id,
        mods: mods.iter().map(LaunchModEntry::from).collect(),
        config_digests: instance_dir.map(compute_config_digests).unwrap_or_default(),
    };
    db.set_setting(
        &format!("last_good_launch:{scope_key}"),
        Some(&serde_json::to_string(&record)?),
    )?;
    Ok(record)
}

pub fn get_last_good_launch(
    db: &Database,
    scope_key: &str,
) -> AppResult<Option<LastGoodLaunchRecord>> {
    let raw = db.get_setting(&format!("last_good_launch:{scope_key}"))?;
    Ok(raw.as_deref().map(serde_json::from_str).transpose()?)
}

fn change(old: Option<&LaunchModEntry>, new: Option<&LaunchModEntry>) -> ModChangeEntry {
    let item = new.or(old).expect("a change has at least one side");
    ModChangeEntry {
        mod_id: item.mod_id.clone(),
        name: item.name.clone(),
        old_version: old.map(|m| m.version.clone()),
        new_version: new.map(|m| m.version.clone()),
        old_hash: old.map(|m| m.mod_hash.clone()),
        new_hash: new.map(|m| m.mod_hash.clone()),
    }
}

pub fn diff_since_last_good(
    last_good: &LastGoodLaunchRecord,
    current_mods: &[PresetModItem],
    current_configs: &[ConfigDigestEntry],
    latest_snapshot: Option<(String, String)>,
) -> RecentChangesSummary {
    let (recommended_snapshot_id, recommended_snapshot_label) = latest_snapshot.unzip();
    let mut diff = RecentChangesSummary {
        last_good_at: last_good.recorded_at.clone(),
        recommended_snapshot_id,
        recommended_snapshot_label,
        ..Default::default()
    };

    // Reserve exact matches first so duplicate mod IDs don't steal unchanged builds.
    let mut old: Vec<_> = last_good.mods.iter().collect();
    let mut current: Vec<_> = current_mods.iter().map(LaunchModEntry::from).collect();
    for exact in [true, false] {
        current.retain(|m| {
            let Some(i) = old.iter().position(|prev| {
                if exact {
                    prev.mod_hash == m.mod_hash
                } else if matches!(m.mod_id.as_str(), "" | "unknown") {
                    prev.mod_id == m.mod_id && prev.file_name == m.file_name
                } else {
                    prev.mod_id == m.mod_id
                }
            }) else {
                return true;
            };
            let prev = old.remove(i);
            if !exact || prev.version != m.version {
                diff.updated_mods.push(change(Some(prev), Some(m)));
            }
            if prev.enabled != m.enabled {
                diff.toggled_mods.push(change(Some(prev), Some(m)));
            }
            false
        });
    }
    diff.removed_mods = old.into_iter().map(|m| change(Some(m), None)).collect();
    diff.added_mods = current.iter().map(|m| change(None, Some(m))).collect();

    let mut configs: BTreeMap<_, _> = last_good
        .config_digests
        .iter()
        .map(|c| (&c.rel_path, c))
        .collect();
    for config in current_configs {
        if configs.remove(&config.rel_path) != Some(config) {
            diff.changed_configs.push(config.rel_path.clone());
        }
    }
    diff.changed_configs.extend(configs.into_keys().cloned());
    diff.changed_configs.sort();
    diff
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, version: &str) -> PresetModItem {
        let hash = format!("{id}-{version}");
        serde_json::from_value(serde_json::json!({
            "presetId":"p", "modHash":hash, "fileName":format!("{hash}.jar"),
            "enabled":true, "addedAt":"", "modInfo":{
                "hash":hash, "modId":id, "name":id, "version":version,
                "description":"", "authors":[], "loader":"fabric", "fileSize":1,
                "defaultFileName":"a.jar", "hasIcon":false,"dependencies":[],
                "importedAt":"", "presetCount":0, "presetNames":[]
            }
        }))
        .unwrap()
    }

    #[test]
    fn scoped_round_trip_and_stable_bounded_digests() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("config");
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::write(dir.join("z"), b"z").unwrap();
        fs::write(dir.join("a/test"), b"abc").unwrap();
        fs::File::create(dir.join("large"))
            .unwrap()
            .set_len(2 * 1024 * 1024 + 1)
            .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("z"), dir.join("link")).unwrap();
        let db = Database::open(Path::new(":memory:")).unwrap();
        let record = record_successful_launch(
            &db,
            "preset:p",
            Some("p".into()),
            None,
            Some(temp.path()),
            &[item("demo", "1")],
            Some("s".into()),
        )
        .unwrap();
        assert_eq!(record.config_digests, compute_config_digests(temp.path()));
        assert_eq!(record.config_digests.len(), 2);
        assert_eq!(record.config_digests[0].rel_path, "config/a/test");
        assert_eq!(
            record.config_digests[0].sha256,
            CasStorage::hash_bytes(b"abc")
        );
        assert_eq!(get_last_good_launch(&db, "preset:p").unwrap(), Some(record));
        assert!(get_last_good_launch(&db, "version:p").unwrap().is_none());
    }

    #[test]
    fn diff_matches_exact_builds_and_reports_config_add_edit_delete() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("config");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("edit"), "old").unwrap();
        fs::write(dir.join("gone"), "old").unwrap();
        let db = Database::open(Path::new(":memory:")).unwrap();
        let record = record_successful_launch(
            &db,
            "version:v",
            None,
            Some("v".into()),
            Some(temp.path()),
            &[item("a", "1"), item("a", "2"), item("removed", "1")],
            None,
        )
        .unwrap();
        fs::write(dir.join("edit"), "new").unwrap();
        fs::rename(dir.join("gone"), dir.join("added")).unwrap();
        let mut toggled = item("a", "1");
        toggled.enabled = false;
        let diff = diff_since_last_good(
            &record,
            &[item("a", "3"), toggled, item("added", "1")],
            &compute_config_digests(temp.path()),
            Some(("s".into(), "latest".into())),
        );
        assert_eq!(diff.updated_mods.len(), 1);
        assert_eq!(diff.updated_mods[0].old_hash.as_deref(), Some("a-2"));
        assert_eq!(diff.updated_mods[0].new_version.as_deref(), Some("3"));
        assert_eq!(diff.toggled_mods[0].new_hash.as_deref(), Some("a-1"));
        assert_eq!(diff.removed_mods[0].mod_id, "removed");
        assert_eq!(diff.added_mods[0].mod_id, "added");
        assert_eq!(
            diff.changed_configs,
            ["config/added", "config/edit", "config/gone"]
        );
        assert_eq!(diff.recommended_snapshot_id.as_deref(), Some("s"));
    }
}
