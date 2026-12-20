use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::ProtocolHandlerStatus;

const SCHEMES: [&str; 2] = ["modrinth", "curseforge"];

pub fn extract_deep_link_from_args<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    args.into_iter().find(|arg| {
        arg.split_once("://")
            .is_some_and(|(scheme, _)| SCHEMES.iter().any(|s| scheme.eq_ignore_ascii_case(s)))
    })
}

#[cfg(any(windows, test))]
fn executable(command: &str) -> &str {
    let command = command.trim();
    if let Some(quoted) = command.strip_prefix('"') {
        return quoted.split('"').next().unwrap_or_default();
    }
    // Some launchers register an unquoted absolute path containing spaces.
    // Stop at the first executable, before any executable in the arguments.
    if command.as_bytes().get(1) == Some(&b':') || command.starts_with(r"\\") {
        if let Some(index) = command
            .as_bytes()
            .windows(4)
            .enumerate()
            .find_map(|(i, bytes)| {
                (bytes.eq_ignore_ascii_case(b".exe")
                    && command
                        .as_bytes()
                        .get(i + 4)
                        .is_none_or(u8::is_ascii_whitespace))
                .then_some(i + 4)
            })
        {
            return &command[..index];
        }
    }
    command.split_whitespace().next().unwrap_or_default()
}

#[cfg(any(windows, test))]
fn classify(command: &str, current: &str) -> (&'static str, Option<String>) {
    let exe = executable(command);
    if command.trim().is_empty() {
        return ("unregistered", None);
    }
    let normalize = |s: &str| {
        let path = s.replace('/', "\\");
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_lowercase()
    };
    let path = normalize(exe);
    let current = normalize(current);
    let name = path.rsplit('\\').next().unwrap_or_default();
    if path == current {
        return ("registered_current", Some("CraftShelf".into()));
    }
    if name == "craftshelf.exe" || (!name.is_empty() && Some(name) == current.rsplit('\\').next()) {
        return ("registered_stale", Some("CraftShelf".into()));
    }
    let labels = [
        ("modrinth", "Modrinth App"),
        ("curseforge", "CurseForge"),
        ("prismlauncher", "Prism Launcher"),
        ("prism launcher", "Prism Launcher"),
        ("hmcl", "HMCL"),
        ("pcl", "PCL2"),
        ("atlauncher", "ATLauncher"),
    ];
    let label = [name, &path]
        .into_iter()
        .find_map(|s| {
            labels
                .iter()
                .find(|(needle, _)| s.contains(needle))
                .map(|(_, label)| *label)
        })
        .unwrap_or_else(|| exe.rsplit(['/', '\\']).next().unwrap_or(exe));
    ("owned_by_other", Some(label.into()))
}

pub fn get_protocol_handler_statuses(db: &Database) -> AppResult<Vec<ProtocolHandlerStatus>> {
    SCHEMES
        .iter()
        .map(|s| handler(db, s, Action::Inspect))
        .collect()
}

pub fn register_protocol_handler(db: &Database, scheme: &str) -> AppResult<ProtocolHandlerStatus> {
    handler(db, scheme, Action::Register)
}

pub fn unregister_protocol_handler(
    db: &Database,
    scheme: &str,
) -> AppResult<ProtocolHandlerStatus> {
    handler(db, scheme, Action::Unregister)
}

enum Action {
    Inspect,
    Register,
    Unregister,
}

fn handler(db: &Database, scheme: &str, action: Action) -> AppResult<ProtocolHandlerStatus> {
    if !SCHEMES.contains(&scheme) {
        return Err(AppError::InvalidInput("不支持的链接协议".into()));
    }
    #[cfg(windows)]
    {
        registry::apply(db, scheme, action)
    }
    #[cfg(not(windows))]
    {
        let _ = (db, action);
        Ok(ProtocolHandlerStatus {
            scheme: scheme.into(),
            state: "unsupported_os".into(),
            current_command: None,
            owner_label: None,
            has_backup: false,
            backup_owner_label: None,
        })
    }
}

#[cfg(windows)]
mod registry {
    use super::*;
    use std::io;
    use std::sync::Mutex;
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};

    const COMMAND: &str = r"shell\open\command";
    const ICON: &str = "DefaultIcon";

    // Missing values are distinct from empty strings. Never treat an access
    // error as an unowned key or as permission to discard a backup.
    fn optional<T>(value: io::Result<T>) -> io::Result<Option<T>> {
        match value {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    #[derive(Default, Debug, PartialEq)]
    struct HandlerValues {
        command: Option<String>,
        icon: Option<String>,
        desc: Option<String>,
    }

    impl HandlerValues {
        fn read(root: &RegKey, path: &str) -> AppResult<Self> {
            let Some(key) = optional(root.open_subkey(path))? else {
                return Ok(Self::default());
            };
            let read = |sub| optional(key.open_subkey(sub).and_then(|k| k.get_value("")));
            Ok(Self {
                command: read(COMMAND)?,
                icon: read(ICON)?,
                desc: optional(key.get_value(""))?,
            })
        }

        fn write(&self, root: &RegKey, path: &str) -> AppResult<()> {
            let (key, _) = root.create_subkey(path)?;
            key.set_value("URL Protocol", &"")?;
            let set_default = |key: &RegKey, value: &Option<String>| -> io::Result<()> {
                if let Some(value) = value {
                    key.set_value("", value)?;
                } else {
                    optional(key.delete_value(""))?;
                }
                Ok(())
            };
            set_default(&key, &self.desc)?;
            set_default(&key.create_subkey(ICON)?.0, &self.icon)?;
            // Switch ownership last, so an interrupted restore can be retried.
            set_default(&key.create_subkey(COMMAND)?.0, &self.command)?;
            Ok(())
        }

        fn backup(&self, db: &Database, prefix: &str) -> AppResult<()> {
            db.set_settings_atomic(&[
                (&format!("{prefix}_command"), self.command.as_deref()),
                (&format!("{prefix}_icon"), self.icon.as_deref()),
                (&format!("{prefix}_desc"), self.desc.as_deref()),
            ])
        }

        fn load_backup(db: &Database, prefix: &str) -> AppResult<Self> {
            Ok(Self {
                command: db.get_setting(&format!("{prefix}_command"))?,
                icon: db.get_setting(&format!("{prefix}_icon"))?,
                desc: db.get_setting(&format!("{prefix}_desc"))?,
            })
        }
    }

    #[test]
    fn backup_replaces_and_clears_all_three_settings() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        let prefix = "protocol_backup_modrinth";
        let mut values = HandlerValues {
            command: Some(r#""C:\Modrinth App\Modrinth.exe" "%1""#.into()),
            icon: Some("app.ico".into()),
            desc: Some("URL:Modrinth Protocol".into()),
        };
        values.backup(&db, prefix).unwrap();
        assert_eq!(HandlerValues::load_backup(&db, prefix).unwrap(), values);
        values.command = Some("PrismLauncher.exe %1".into());
        values.icon = None;
        values.desc = Some(String::new());
        values.backup(&db, prefix).unwrap();
        assert_eq!(HandlerValues::load_backup(&db, prefix).unwrap(), values);
        HandlerValues::default().backup(&db, prefix).unwrap();
        assert_eq!(
            HandlerValues::load_backup(&db, prefix).unwrap(),
            HandlerValues::default()
        );
    }

    pub(super) fn apply(
        db: &Database,
        scheme: &str,
        action: Action,
    ) -> AppResult<ProtocolHandlerStatus> {
        static LOCK: Mutex<()> = Mutex::new(());
        let _guard = LOCK
            .lock()
            .map_err(|_| AppError::Other("协议注册锁异常".into()))?;
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let path = format!(r"Software\Classes\{scheme}");
        let current = std::env::current_exe()?;
        let exe = current
            .to_str()
            .ok_or_else(|| AppError::InvalidInput("程序路径编码无效".into()))?;
        let exe = exe.strip_prefix(r"\\?\").unwrap_or(exe);
        let prefix = format!("protocol_backup_{scheme}");
        let original = HandlerValues::read(&root, &path)?;
        let state = classify(original.command.as_deref().unwrap_or_default(), exe).0;
        match action {
            Action::Inspect => (),
            Action::Register => {
                match state {
                    "owned_by_other" => original.backup(db, &prefix)?,
                    "unregistered" => HandlerValues::default().backup(db, &prefix)?,
                    _ => (),
                }
                let platform = if scheme == "modrinth" {
                    "Modrinth"
                } else {
                    "CurseForge"
                };
                HandlerValues {
                    command: Some(format!(r#""{exe}" "%1""#)),
                    icon: Some(format!(r#""{exe}",0"#)),
                    desc: Some(format!("URL:{platform} Protocol")),
                }
                .write(&root, &path)?;
            }
            Action::Unregister => {
                if matches!(state, "registered_current" | "registered_stale") {
                    let backup = HandlerValues::load_backup(db, &prefix)?;
                    if backup.command.is_some() {
                        backup.write(&root, &path)?;
                    } else {
                        root.delete_subkey_all(&path)?;
                    }
                }
                HandlerValues::default().backup(db, &prefix)?;
            }
        }
        let current_command = HandlerValues::read(&root, &path)?.command;
        let (state, owner_label) = classify(current_command.as_deref().unwrap_or_default(), exe);
        let backup = db.get_setting(&format!("{prefix}_command"))?;
        Ok(ProtocolHandlerStatus {
            scheme: scheme.into(),
            state: state.into(),
            current_command,
            owner_label,
            has_backup: backup.is_some(),
            backup_owner_label: backup.and_then(|s| classify(&s, exe).1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unlisted_schemes_before_accessing_registry() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        for scheme in ["", "https", r"modrinth\shell", "curseforge/command"] {
            assert!(register_protocol_handler(&db, scheme).is_err());
            assert!(unregister_protocol_handler(&db, scheme).is_err());
        }
    }

    #[test]
    fn finds_first_protocol_argument_only() {
        let args = [
            "-x",
            "https://modrinth.com",
            "xmodrinth://",
            "CuRsEfOrGe://install?addonId=1",
            "modrinth://version/A",
        ];
        assert_eq!(
            extract_deep_link_from_args(args.map(str::to_owned)).as_deref(),
            Some(args[3])
        );
        assert!(extract_deep_link_from_args(["modrinth:/bad".into()]).is_none());
    }

    #[test]
    fn detects_portable_moves_and_quoted_paths() {
        let current = r"C:\My Apps\CraftShelf.exe";
        assert_eq!(
            classify(r"C:\My Apps\CraftShelf.EXE %1", current).0,
            "registered_current"
        );
        assert_eq!(
            classify(r#" "\\?\c:\MY Apps\CRAFTSHELF.EXE" "%1""#, current).0,
            "registered_current"
        );
        assert_eq!(
            classify(r"D:\old\CraftShelf.exe %1", current).0,
            "registered_stale"
        );
        assert_eq!(
            classify(r"D:\old\portable.exe %1", r"C:\portable.exe").0,
            "registered_stale"
        );
        assert_eq!(classify("", current), ("unregistered", None));
        assert_eq!(
            classify(r#"other.exe "C:\My Apps\CraftShelf.exe""#, current).0,
            "owned_by_other"
        );
    }

    #[test]
    fn identifies_launchers_from_executable_or_parent() {
        for (path, label) in [
            (r"C:\Modrinth App\Launcher.exe", "Modrinth App"),
            ("CurseForge.exe", "CurseForge"),
            ("PrismLauncher.exe", "Prism Launcher"),
            ("HMCL-3.exe", "HMCL"),
            ("PCL.exe", "PCL2"),
            ("ATLauncher.exe", "ATLauncher"),
            (r"C:\tools\Example.exe", "Example.exe"),
        ] {
            let (state, owner) = classify(&format!(r#""{path}" "%1""#), "CraftShelf.exe");
            assert_eq!(state, "owned_by_other");
            assert_eq!(owner.as_deref(), Some(label));
        }
    }
}
