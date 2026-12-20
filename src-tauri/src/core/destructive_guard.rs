use crate::core::game_launcher::RunningGameRegistry;
use crate::core::storage::{normalize_path_for_compare, paths_equal};
use crate::core::version_scanner::{validate_version_id, version_dir};
use crate::error::{AppError, AppResult};
use crate::models::RunningGameInfo;
use std::path::{Path, PathBuf};

fn within(path: &Path, base: &Path) -> bool {
    normalize_path_for_compare(path).starts_with(normalize_path_for_compare(base))
}

fn ensure_idle(
    games: &[RunningGameInfo],
    action: &str,
    affected: impl Fn(&RunningGameInfo) -> bool,
) -> AppResult<()> {
    if let Some(game) = games.iter().find(|game| affected(game)) {
        return Err(AppError::GameRunning(format!(
            "游戏 {} 正在运行，请先关闭游戏再{}。",
            game.version_id, action
        )));
    }
    Ok(())
}

pub fn ensure_version_not_running(
    running_games: &RunningGameRegistry,
    root_path: &Path,
    version_id: &str,
    action_label: &str,
) -> AppResult<()> {
    check_version(&running_games.list(), root_path, version_id, action_label)
}

fn check_version(games: &[RunningGameInfo], root: &Path, id: &str, action: &str) -> AppResult<()> {
    validate_version_id(id)?;
    let versions = root.join("versions");
    let target = versions.join(id);
    // Match game_launcher::launch_game's isolation rules. Other isolated
    // instances under versions/ do not use the shared root as their game dir.
    let isolated = target.join("mods").is_dir()
        || target.join("saves").is_dir()
        || target.join("PCL/Setup.ini").is_file();
    ensure_idle(games, action, |game| {
        let dir = Path::new(&game.game_dir);
        (game.version_id == id && paths_equal(Path::new(&game.root_path), root))
            || within(dir, &target)
            || (!isolated && within(dir, root) && !within(dir, &versions))
    })
}

pub fn ensure_mods_dir_not_running(
    running_games: &RunningGameRegistry,
    mods_dir: &Path,
    action_label: &str,
) -> AppResult<()> {
    ensure_idle(&running_games.list(), action_label, |game| {
        uses_mods_dir(game, mods_dir)
    })
}

fn uses_mods_dir(game: &RunningGameInfo, mods_dir: &Path) -> bool {
    let dir = Path::new(&game.game_dir);
    paths_equal(&dir.join("mods"), mods_dir) || within(mods_dir, dir)
}

pub fn ensure_no_running_games_in_root(
    running_games: &RunningGameRegistry,
    root_path: &Path,
    action_label: &str,
) -> AppResult<()> {
    ensure_idle(&running_games.list(), action_label, |game| {
        uses_root(game, root_path)
    })
}

fn uses_root(game: &RunningGameInfo, root: &Path) -> bool {
    paths_equal(Path::new(&game.root_path), root) || within(Path::new(&game.game_dir), root)
}

/// Allow a missing destination for rename/install. version_dir validates the
/// ID and rejects links (including dangling links) and Windows reparse points
/// at the root, versions directory, and leaf before returning the path.
pub fn validate_managed_version_dir(root_path: &Path, version_id: &str) -> AppResult<PathBuf> {
    let target = version_dir(root_path, version_id)?;
    if !root_path.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "无效的游戏根目录：{}",
            root_path.display()
        )));
    }
    let versions = root_path.join("versions");
    for dir in [&versions, &target] {
        if dir.try_exists()? && !dir.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "版本路径不是目录：{}",
                dir.display()
            )));
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn game(root: &Path, id: &str, dir: &Path) -> RunningGameInfo {
        RunningGameInfo {
            instance_id: "instance".into(),
            version_id: id.into(),
            root_path: root.to_string_lossy().into_owned(),
            game_dir: dir.to_string_lossy().into_owned(),
            pid: 1,
            player_name: String::new(),
            account_type: String::new(),
            java_path: String::new(),
            started_at: String::new(),
        }
    }

    #[test]
    fn empty_registry_allows_operations() {
        let registry = RunningGameRegistry::default();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        ensure_version_not_running(&registry, root, "a", "删除").unwrap();
        ensure_mods_dir_not_running(&registry, &root.join("mods"), "同步").unwrap();
        ensure_no_running_games_in_root(&registry, root, "迁移").unwrap();
    }

    #[test]
    fn version_checks_identity_and_nested_game_dirs_without_prefix_collisions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let other = root.with_extension("other");
        let unrelated = game(&other, "a", &other);
        let sibling = game(root, "ab", &root.join("versions/ab"));
        let mut games = vec![unrelated, sibling];
        check_version(&games, root, "a", "删除").unwrap();
        for active in [
            game(&root.join("."), "a", &other),
            game(&other, "b", &root.join("versions/a")),
            game(&other, "b", &root.join("versions/a/subdir")),
        ] {
            games.push(active);
            let error = check_version(&games, root, "a", "删除").unwrap_err();
            assert!(matches!(error, AppError::GameRunning(_)));
            assert_eq!(error.to_dto().code, "GAME_RUNNING");
            assert!(error.to_string().contains("删除"));
            games.pop();
        }
    }

    #[test]
    fn shared_game_only_blocks_other_shared_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let games = [game(root, "shared", root)];
        let target = root.join("versions/a");
        fs::create_dir_all(&target).unwrap();
        assert!(check_version(&games, root, "a", "重命名").is_err());
        fs::create_dir(target.join("mods")).unwrap();
        check_version(&games, root, "a", "重命名").unwrap();
    }

    #[test]
    fn mods_and_root_checks_use_directory_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("versions/a");
        let active = game(root, "a", &dir);
        for path in [
            dir.clone(),
            dir.join("mods"),
            dir.join("sub/../custom/mods"),
        ] {
            assert!(uses_mods_dir(&active, &path));
        }
        assert!(!uses_mods_dir(&active, &root.join("versions/ab/mods")));
        assert!(!uses_mods_dir(&active, &root.join("mods")));
        assert!(uses_root(&active, root));
        assert!(uses_root(&active, &dir));
        assert!(!uses_root(&active, &root.join("versions/b")));
        assert!(uses_root(
            &game(root, "a", &root.with_extension("external")),
            root
        ));
    }

    #[test]
    fn validates_managed_directories_and_new_destinations() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let target = root.join("versions/a");
        assert_eq!(validate_managed_version_dir(root, "a").unwrap(), target);
        fs::create_dir_all(&target).unwrap();
        assert_eq!(validate_managed_version_dir(root, "a").unwrap(), target);
        for id in ["", ".", "..", "../a", r"..\a", "NUL", "x.", "a:b"] {
            assert!(validate_managed_version_dir(root, id).is_err(), "{id}");
        }
        let file = root.join("versions/file");
        fs::write(&file, "").unwrap();
        assert!(validate_managed_version_dir(&file, "a").is_err());
        assert!(validate_managed_version_dir(root, "file").is_err());
        assert!(validate_managed_version_dir(&root.join("missing"), "a").is_err());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_links_at_versions_or_leaf_even_when_dangling() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as link;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir as link;
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        for (name, rel, dest) in [
            ("one", "versions", outside.clone()),
            ("two", "versions/a", outside.clone()),
            ("three", "versions/a", outside.join("missing")),
        ] {
            let root = tmp.path().join(name);
            let path = root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let result = link(dest, path);
            #[cfg(windows)]
            if result
                .as_ref()
                .is_err_and(|e| e.raw_os_error() == Some(1314))
            {
                return; // Windows without developer mode or symlink privilege.
            }
            result.unwrap();
            assert!(matches!(
                validate_managed_version_dir(&root, "a"),
                Err(AppError::InvalidInput(_))
            ));
        }
    }
}
