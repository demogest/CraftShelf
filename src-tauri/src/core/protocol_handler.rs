use crate::core::env_detector::display_path;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::ProtocolHandlerStatus;
use std::path::{Path, PathBuf};

const SCHEMES: [&str; 2] = ["modrinth", "curseforge"];
pub const MRPACK_SCHEME: &str = "mrpack";
#[cfg(any(windows, target_os = "linux", test))]
const MRPACK_MIME: &str = "application/x-modrinth-modpack+zip";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchPayload {
    DeepLink(String),
    ModpackFile(PathBuf),
}

fn is_deep_link(arg: &str) -> bool {
    arg.split_once("://")
        .is_some_and(|(scheme, _)| SCHEMES.iter().any(|s| scheme.eq_ignore_ascii_case(s)))
}

pub fn is_mrpack_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mrpack"))
}

fn decode_local_file_url(arg: &str) -> Option<PathBuf> {
    if arg.len() < 7 || !arg[..7].eq_ignore_ascii_case("file://") {
        return None;
    }
    let rest = &arg[7..];
    // Accept only empty host (`file:///...`) or `localhost` (`file://localhost/...`).
    let encoded_path = if rest.starts_with('/') {
        rest
    } else if rest.len() >= 10 && rest[..10].eq_ignore_ascii_case("localhost/") {
        &rest[9..]
    } else {
        return None;
    };
    let decoded = percent_encoding::percent_decode_str(encoded_path)
        .decode_utf8()
        .ok()?;
    if decoded.contains('\0') {
        return None;
    }
    #[cfg(windows)]
    let path_str = {
        let b = decoded.as_bytes();
        if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
            &decoded[1..]
        } else {
            &decoded
        }
    };
    #[cfg(not(windows))]
    let path_str = decoded.as_ref();
    Some(PathBuf::from(path_str))
}

fn resolve_mrpack_arg(arg: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some(file_path) = decode_local_file_url(trimmed) {
        file_path
    } else if trimmed.contains("://") {
        return None;
    } else {
        let raw = PathBuf::from(trimmed);
        if raw.is_relative() {
            match cwd {
                Some(base) => base.join(&raw),
                None => raw,
            }
        } else {
            raw
        }
    };
    if !is_mrpack_extension(&candidate) || !candidate.is_file() {
        return None;
    }
    let resolved = std::fs::canonicalize(&candidate).unwrap_or(candidate);
    Some(PathBuf::from(display_path(&resolved)))
}

pub fn extract_deep_link_from_args<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    args.into_iter().find(|arg| is_deep_link(arg))
}

pub fn extract_modpack_file_from_args<I: IntoIterator<Item = String>>(args: I) -> Option<PathBuf> {
    extract_modpack_file_from_args_with_cwd(args, None)
}

pub fn extract_modpack_file_from_args_with_cwd<I: IntoIterator<Item = String>>(
    args: I,
    cwd: Option<&Path>,
) -> Option<PathBuf> {
    args.into_iter()
        .find_map(|arg| resolve_mrpack_arg(&arg, cwd))
}

pub fn extract_launch_payload_from_args<I: IntoIterator<Item = String>>(
    args: I,
) -> Option<LaunchPayload> {
    extract_launch_payload_from_args_with_cwd(args, None)
}

pub fn extract_launch_payload_from_args_with_cwd<I: IntoIterator<Item = String>>(
    args: I,
    cwd: Option<&Path>,
) -> Option<LaunchPayload> {
    for arg in args {
        if is_deep_link(&arg) {
            return Some(LaunchPayload::DeepLink(arg));
        }
        if let Some(path) = resolve_mrpack_arg(&arg, cwd) {
            return Some(LaunchPayload::ModpackFile(path));
        }
    }
    None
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

#[cfg(any(windows, target_os = "linux", test))]
fn detect_launcher_label(haystack: &str) -> Option<&'static str> {
    let lower = haystack.to_ascii_lowercase();
    let labels = [
        ("modrinth", "Modrinth App"),
        ("curseforge", "CurseForge"),
        ("prismlauncher", "Prism Launcher"),
        ("prism launcher", "Prism Launcher"),
        ("multimc", "MultiMC"),
        ("hmcl", "HMCL"),
        ("pcl", "PCL2"),
        ("atlauncher", "ATLauncher"),
    ];
    labels
        .iter()
        .find(|(needle, _)| lower.contains(needle))
        .map(|(_, label)| *label)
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
    let label = detect_launcher_label(name)
        .or_else(|| detect_launcher_label(&path))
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

pub fn get_mrpack_association_status(db: &Database) -> AppResult<ProtocolHandlerStatus> {
    mrpack_handler(db, Action::Inspect)
}

pub fn register_mrpack_association(db: &Database) -> AppResult<ProtocolHandlerStatus> {
    mrpack_handler(db, Action::Register)
}

pub fn unregister_mrpack_association(db: &Database) -> AppResult<ProtocolHandlerStatus> {
    mrpack_handler(db, Action::Unregister)
}

#[derive(Clone, Copy)]
enum Action {
    Inspect,
    Register,
    Unregister,
}

fn handler(db: &Database, scheme: &str, action: Action) -> AppResult<ProtocolHandlerStatus> {
    if !SCHEMES.contains(&scheme) {
        return Err(AppError::InvalidInput("不支持的链接协议".into()));
    }
    apply_target(db, scheme, action)
}

fn mrpack_handler(db: &Database, action: Action) -> AppResult<ProtocolHandlerStatus> {
    apply_target(db, MRPACK_SCHEME, action)
}

fn apply_target(db: &Database, target: &str, action: Action) -> AppResult<ProtocolHandlerStatus> {
    #[cfg(windows)]
    {
        if target == MRPACK_SCHEME {
            registry::apply_mrpack(db, action)
        } else {
            registry::apply(db, target, action)
        }
    }
    #[cfg(target_os = "linux")]
    {
        linux_xdg::apply(db, target, action)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (db, target);
        match action {
            Action::Inspect => Ok(ProtocolHandlerStatus {
                scheme: target.into(),
                state: "bundle_managed".into(),
                current_command: Some("macOS Info.plist (Launch Services)".into()),
                owner_label: Some("macOS 应用包".into()),
                has_backup: false,
                backup_owner_label: None,
            }),
            Action::Register | Action::Unregister => Err(AppError::InvalidInput(
                "macOS 通过应用包 Info.plist 托管协议与 .mrpack 关联，请在系统设置或访达「显示简介 → 打开方式」中修改"
                    .into(),
            )),
        }
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (db, action);
        Ok(ProtocolHandlerStatus {
            scheme: target.into(),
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
    const MRPACK_EXT_KEY: &str = r"Software\Classes\.mrpack";
    const MRPACK_PROGID: &str = "CraftShelf.Mrpack";
    const MRPACK_PROGID_KEY: &str = r"Software\Classes\CraftShelf.Mrpack";
    const MRPACK_BACKUP_PREFIX: &str = "file_assoc_backup_mrpack";

    fn registry_lock() -> &'static Mutex<()> {
        static LOCK: Mutex<()> = Mutex::new(());
        &LOCK
    }

    // Missing values are distinct from empty strings. Never treat an access
    // error as an unowned key or as permission to discard a backup.
    fn optional<T>(value: io::Result<T>) -> io::Result<Option<T>> {
        match value {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn current_exe_str() -> AppResult<String> {
        let current = std::env::current_exe()?;
        let exe = current
            .to_str()
            .ok_or_else(|| AppError::InvalidInput("程序路径编码无效".into()))?;
        Ok(exe.strip_prefix(r"\\?\").unwrap_or(exe).to_string())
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

        fn write(&self, root: &RegKey, path: &str, url_protocol: bool) -> AppResult<()> {
            let (key, _) = root.create_subkey(path)?;
            if url_protocol {
                key.set_value("URL Protocol", &"")?;
            }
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

    #[derive(Default, Debug, PartialEq)]
    struct MrpackBackup {
        progid: Option<String>,
        content_type: Option<String>,
        command: Option<String>,
    }

    impl MrpackBackup {
        fn save(&self, db: &Database) -> AppResult<()> {
            db.set_settings_atomic(&[
                (
                    &format!("{MRPACK_BACKUP_PREFIX}_progid"),
                    self.progid.as_deref(),
                ),
                (
                    &format!("{MRPACK_BACKUP_PREFIX}_content_type"),
                    self.content_type.as_deref(),
                ),
                (
                    &format!("{MRPACK_BACKUP_PREFIX}_command"),
                    self.command.as_deref(),
                ),
            ])
        }

        fn load(db: &Database) -> AppResult<Self> {
            Ok(Self {
                progid: db.get_setting(&format!("{MRPACK_BACKUP_PREFIX}_progid"))?,
                content_type: db.get_setting(&format!("{MRPACK_BACKUP_PREFIX}_content_type"))?,
                command: db.get_setting(&format!("{MRPACK_BACKUP_PREFIX}_command"))?,
            })
        }

        fn has_any(&self) -> bool {
            self.progid.is_some() || self.command.is_some()
        }

        fn owner_label(&self, exe: &str) -> Option<String> {
            self.command
                .as_deref()
                .and_then(|cmd| classify(cmd, exe).1)
                .or_else(|| {
                    self.progid.as_deref().map(|pid| {
                        detect_launcher_label(pid)
                            .unwrap_or(pid)
                            .to_string()
                    })
                })
        }
    }

    fn inspect_mrpack(root: &RegKey, exe: &str) -> AppResult<(MrpackBackup, &'static str, Option<String>)> {
        let Some(ext_key) = optional(root.open_subkey(MRPACK_EXT_KEY))? else {
            return Ok((MrpackBackup::default(), "unregistered", None));
        };
        let progid: Option<String> = optional(ext_key.get_value(""))?;
        let content_type: Option<String> = optional(ext_key.get_value("Content Type"))?;
        let clean_progid = progid.as_deref().map(str::trim).filter(|s| !s.is_empty());

        let direct_command: Option<String> =
            optional(ext_key.open_subkey(COMMAND).and_then(|k| k.get_value("")))?;

        let (resolved_cmd, state, owner) = if let Some(pid) = clean_progid {
            let pid_path = format!(r"Software\Classes\{pid}");
            let pid_cmd = HandlerValues::read(root, &pid_path)?.command;
            if pid.eq_ignore_ascii_case(MRPACK_PROGID) {
                let (cls, owner) = classify(pid_cmd.as_deref().unwrap_or_default(), exe);
                let effective_state = if cls == "unregistered" {
                    "registered_stale"
                } else {
                    cls
                };
                (pid_cmd, effective_state, owner.or_else(|| Some("CraftShelf".into())))
            } else if let Some(cmd) = pid_cmd.as_deref().filter(|s| !s.trim().is_empty()) {
                let (_, owner) = classify(cmd, exe);
                (pid_cmd, "owned_by_other", owner)
            } else {
                let label = detect_launcher_label(pid).unwrap_or(pid).to_string();
                (None, "owned_by_other", Some(label))
            }
        } else if let Some(cmd) = direct_command.as_deref().filter(|s| !s.trim().is_empty()) {
            let (cls, owner) = classify(cmd, exe);
            (direct_command.clone(), cls, owner)
        } else {
            (None, "unregistered", None)
        };

        let snapshot = MrpackBackup {
            progid,
            content_type,
            command: resolved_cmd,
        };
        Ok((snapshot, state, owner))
    }

    pub(super) fn apply_mrpack(db: &Database, action: Action) -> AppResult<ProtocolHandlerStatus> {
        let _guard = registry_lock()
            .lock()
            .map_err(|_| AppError::Other("文件关联锁异常".into()))?;
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let exe = current_exe_str()?;
        let (original, state, _) = inspect_mrpack(&root, &exe)?;

        match action {
            Action::Inspect => (),
            Action::Register => {
                match state {
                    "owned_by_other" => original.save(db)?,
                    "unregistered" => MrpackBackup::default().save(db)?,
                    _ => (),
                }
                HandlerValues {
                    command: Some(format!(r#""{exe}" "%1""#)),
                    icon: Some(format!(r#""{exe}",0"#)),
                    desc: Some("Modrinth 整合包 (.mrpack)".into()),
                }
                .write(&root, MRPACK_PROGID_KEY, false)?;

                let (ext_key, _) = root.create_subkey(MRPACK_EXT_KEY)?;
                ext_key.set_value("", &MRPACK_PROGID)?;
                ext_key.set_value("Content Type", &MRPACK_MIME)?;
            }
            Action::Unregister => {
                if matches!(state, "registered_current" | "registered_stale") {
                    let backup = MrpackBackup::load(db)?;
                    if let Some(prev_pid) = backup
                        .progid
                        .as_deref()
                        .filter(|pid| !pid.eq_ignore_ascii_case(MRPACK_PROGID))
                    {
                        let (ext_key, _) = root.create_subkey(MRPACK_EXT_KEY)?;
                        ext_key.set_value("", &prev_pid)?;
                        if let Some(ct) = backup.content_type.as_deref() {
                            ext_key.set_value("Content Type", &ct)?;
                        } else {
                            optional(ext_key.delete_value("Content Type"))?;
                        }
                    } else if backup.content_type.is_some() || backup.command.is_some() {
                        if let Some(ext_key) = optional(root.open_subkey_with_flags(
                            MRPACK_EXT_KEY,
                            winreg::enums::KEY_READ | winreg::enums::KEY_WRITE,
                        ))? {
                            optional(ext_key.delete_value(""))?;
                            if let Some(ct) = backup.content_type.as_deref() {
                                ext_key.set_value("Content Type", &ct)?;
                            } else {
                                optional(ext_key.delete_value("Content Type"))?;
                            }
                        }
                    } else {
                        optional(root.delete_subkey_all(MRPACK_EXT_KEY))?;
                    }
                    optional(root.delete_subkey_all(MRPACK_PROGID_KEY))?;
                }
                MrpackBackup::default().save(db)?;
            }
        }

        let (current, state, owner_label) = inspect_mrpack(&root, &exe)?;
        let backup = MrpackBackup::load(db)?;
        Ok(ProtocolHandlerStatus {
            scheme: MRPACK_SCHEME.into(),
            state: state.into(),
            current_command: current.command.or(current.progid),
            owner_label,
            has_backup: backup.has_any(),
            backup_owner_label: backup.owner_label(&exe),
        })
    }

    pub(super) fn apply(
        db: &Database,
        scheme: &str,
        action: Action,
    ) -> AppResult<ProtocolHandlerStatus> {
        let _guard = registry_lock()
            .lock()
            .map_err(|_| AppError::Other("协议注册锁异常".into()))?;
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let path = format!(r"Software\Classes\{scheme}");
        let exe = current_exe_str()?;
        let prefix = format!("protocol_backup_{scheme}");
        let original = HandlerValues::read(&root, &path)?;
        let state = classify(original.command.as_deref().unwrap_or_default(), &exe).0;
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
                .write(&root, &path, true)?;
            }
            Action::Unregister => {
                if matches!(state, "registered_current" | "registered_stale") {
                    let backup = HandlerValues::load_backup(db, &prefix)?;
                    if backup.command.is_some() {
                        backup.write(&root, &path, true)?;
                    } else {
                        root.delete_subkey_all(&path)?;
                    }
                }
                HandlerValues::default().backup(db, &prefix)?;
            }
        }
        let current_command = HandlerValues::read(&root, &path)?.command;
        let (state, owner_label) = classify(current_command.as_deref().unwrap_or_default(), &exe);
        let backup = db.get_setting(&format!("{prefix}_command"))?;
        Ok(ProtocolHandlerStatus {
            scheme: scheme.into(),
            state: state.into(),
            current_command,
            owner_label,
            has_backup: backup.is_some(),
            backup_owner_label: backup.and_then(|s| classify(&s, &exe).1),
        })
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

    #[test]
    fn mrpack_backup_roundtrips_and_clears() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        let backup = MrpackBackup {
            progid: Some("Modrinth.Mrpack".into()),
            content_type: Some(MRPACK_MIME.into()),
            command: Some(r#""C:\Modrinth App\Modrinth.exe" "%1""#.into()),
        };
        backup.save(&db).unwrap();
        let loaded = MrpackBackup::load(&db).unwrap();
        assert_eq!(loaded, backup);
        assert!(loaded.has_any());
        assert_eq!(
            loaded.owner_label(r"C:\CraftShelf.exe").as_deref(),
            Some("Modrinth App")
        );

        MrpackBackup::default().save(&db).unwrap();
        let cleared = MrpackBackup::load(&db).unwrap();
        assert!(!cleared.has_any());
        assert_eq!(cleared, MrpackBackup::default());
    }
}

#[cfg(any(target_os = "linux", test))]
mod linux_xdg {
    use super::*;

    const DESKTOP_ID: &str = "craftshelf-handler.desktop";

    pub(super) fn mime_for_target(target: &str) -> Option<&'static str> {
        match target {
            "modrinth" => Some("x-scheme-handler/modrinth"),
            "curseforge" => Some("x-scheme-handler/curseforge"),
            MRPACK_SCHEME => Some(MRPACK_MIME),
            _ => None,
        }
    }

    pub(super) fn escape_desktop_exec_path(exe: &str) -> String {
        let mut out = String::with_capacity(exe.len() + 4);
        out.push('"');
        for ch in exe.chars() {
            if matches!(ch, '"' | '\\' | '`' | '$') {
                out.push('\\');
            }
            if ch == '%' {
                out.push('%');
            }
            out.push(ch);
        }
        out.push('"');
        out
    }

    pub(super) fn render_desktop_entry(exe: &str, mime_types: &[String]) -> String {
        let mut mimes = mime_types.to_vec();
        mimes.sort();
        mimes.dedup();
        let mime_line = if mimes.is_empty() {
            String::new()
        } else {
            format!("{};", mimes.join(";"))
        };
        format!(
            "[Desktop Entry]\n\
Type=Application\n\
Name=CraftShelf\n\
Comment=CraftShelf Minecraft Mod & Modpack Handler\n\
Exec={} %u\n\
Terminal=false\n\
NoDisplay=true\n\
Categories=Game;Utility;\n\
MimeType={mime_line}\n",
            escape_desktop_exec_path(exe)
        )
    }

    pub(super) fn parse_desktop_mime_types(content: &str) -> Vec<String> {
        content
            .lines()
            .find_map(|line| line.strip_prefix("MimeType="))
            .map(|val| {
                val.split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn parse_desktop_exec(content: &str) -> Option<String> {
        let raw = content
            .lines()
            .find_map(|line| line.strip_prefix("Exec="))?
            .trim();
        if let Some(rest) = raw.strip_prefix('"') {
            let mut exe = String::new();
            let mut chars = rest.chars();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    if let Some(next) = chars.next() {
                        exe.push(next);
                    }
                } else if ch == '"' {
                    break;
                } else if ch == '%' {
                    if let Some(next) = chars.next() {
                        if next == '%' {
                            exe.push('%');
                        } else {
                            exe.push('%');
                            exe.push(next);
                        }
                    }
                } else {
                    exe.push(ch);
                }
            }
            Some(exe)
        } else {
            raw.split_whitespace().next().map(ToOwned::to_owned)
        }
    }

    pub(super) fn mrpack_mime_xml() -> &'static str {
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n\
  <mime-type type=\"application/x-modrinth-modpack+zip\">\n\
    <comment>Modrinth Modpack</comment>\n\
    <sub-class-of type=\"application/zip\"/>\n\
    <glob pattern=\"*.mrpack\"/>\n\
  </mime-type>\n\
</mime-info>\n"
    }

    pub(super) fn classify_linux_handler(
        default_desktop: &str,
        desktop_exec: Option<&str>,
        current_exe: &str,
    ) -> (&'static str, Option<String>) {
        let trimmed = default_desktop.trim();
        if trimmed.is_empty() {
            return ("unregistered", None);
        }
        if trimmed == DESKTOP_ID {
            return match desktop_exec {
                Some(exec) if exec == current_exe => {
                    ("registered_current", Some("CraftShelf".into()))
                }
                _ => ("registered_stale", Some("CraftShelf".into())),
            };
        }
        let owner = detect_launcher_label(trimmed)
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| trimmed.strip_suffix(".desktop").unwrap_or(trimmed).to_string());
        ("owned_by_other", Some(owner))
    }

    #[cfg(target_os = "linux")]
    fn xdg_data_home() -> AppResult<PathBuf> {
        if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(dir));
        }
        let home = dirs::home_dir()
            .ok_or_else(|| AppError::Other("无法定位用户主目录以配置 XDG 关联".into()))?;
        Ok(home.join(".local").join("share"))
    }

    #[cfg(target_os = "linux")]
    fn query_default_desktop(mime: &str) -> AppResult<String> {
        use std::process::Command;
        let output = Command::new("xdg-mime")
            .args(["query", "default", mime])
            .output()
            .map_err(|e| AppError::Other(format!("无法调用 xdg-mime 查询默认应用: {e}")))?;
        if !output.status.success() {
            return Ok(String::new());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    #[cfg(target_os = "linux")]
    fn set_default_desktop(desktop_id: &str, mime: &str) -> AppResult<()> {
        use std::process::Command;
        let output = Command::new("xdg-mime")
            .args(["default", desktop_id, mime])
            .output()
            .map_err(|e| AppError::Other(format!("无法调用 xdg-mime 设置默认应用: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(AppError::Other(format!(
                "xdg-mime 设置默认应用失败: {}",
                stderr.trim()
            )));
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn apply(
        db: &Database,
        target: &str,
        action: Action,
    ) -> AppResult<ProtocolHandlerStatus> {
        use std::fs;
        use std::process::Command;

        let mime = mime_for_target(target)
            .ok_or_else(|| AppError::InvalidInput("不支持的关联目标".into()))?;
        let data_home = xdg_data_home()?;
        let apps_dir = data_home.join("applications");
        let desktop_path = apps_dir.join(DESKTOP_ID);
        let mime_pkg_path = data_home
            .join("mime")
            .join("packages")
            .join("craftshelf-mrpack.xml");
        let current_exe = std::env::current_exe()?;
        let exe = display_path(&current_exe);
        let backup_key = format!("linux_mime_backup_{target}");

        let existing_content = fs::read_to_string(&desktop_path).unwrap_or_default();
        let existing_exec = parse_desktop_exec(&existing_content);
        let mut mime_types = parse_desktop_mime_types(&existing_content);
        let default_desktop = query_default_desktop(mime)?;
        let (state, _) = classify_linux_handler(&default_desktop, existing_exec.as_deref(), &exe);

        match action {
            Action::Inspect => (),
            Action::Register => {
                match state {
                    "owned_by_other" => db.set_setting(&backup_key, Some(&default_desktop))?,
                    "unregistered" => db.set_setting(&backup_key, None)?,
                    _ => (),
                }
                if target == MRPACK_SCHEME {
                    if let Some(parent) = mime_pkg_path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(&mime_pkg_path, mrpack_mime_xml())?;
                    if let Some(mime_root) = mime_pkg_path.parent().and_then(|p| p.parent()) {
                        let _ = Command::new("update-mime-database").arg(mime_root).output();
                    }
                }
                fs::create_dir_all(&apps_dir)?;
                if !mime_types.iter().any(|m| m == mime) {
                    mime_types.push(mime.to_string());
                }
                fs::write(&desktop_path, render_desktop_entry(&exe, &mime_types))?;
                let _ = Command::new("update-desktop-database").arg(&apps_dir).output();
                set_default_desktop(DESKTOP_ID, mime)?;
            }
            Action::Unregister => {
                mime_types.retain(|m| m != mime);
                if mime_types.is_empty() {
                    let _ = fs::remove_file(&desktop_path);
                } else {
                    fs::write(&desktop_path, render_desktop_entry(&exe, &mime_types))?;
                }
                if target == MRPACK_SCHEME
                    && matches!(state, "registered_current" | "registered_stale")
                {
                    let _ = fs::remove_file(&mime_pkg_path);
                    if let Some(mime_root) = mime_pkg_path.parent().and_then(|p| p.parent()) {
                        let _ = Command::new("update-mime-database").arg(mime_root).output();
                    }
                }
                let _ = Command::new("update-desktop-database").arg(&apps_dir).output();
                if matches!(state, "registered_current" | "registered_stale") {
                    if let Some(prev) = db.get_setting(&backup_key)? {
                        let prev = prev.trim();
                        if !prev.is_empty() && prev != DESKTOP_ID {
                            set_default_desktop(prev, mime)?;
                        }
                    }
                }
                db.set_setting(&backup_key, None)?;
            }
        }

        let updated_content = fs::read_to_string(&desktop_path).unwrap_or_default();
        let updated_exec = parse_desktop_exec(&updated_content);
        let updated_default = query_default_desktop(mime)?;
        let (state, owner_label) =
            classify_linux_handler(&updated_default, updated_exec.as_deref(), &exe);
        let backup = db.get_setting(&backup_key)?;
        Ok(ProtocolHandlerStatus {
            scheme: target.into(),
            state: state.into(),
            current_command: if updated_default.is_empty() {
                None
            } else {
                Some(updated_default)
            },
            owner_label,
            has_backup: backup.is_some(),
            backup_owner_label: backup
                .as_deref()
                .and_then(|id| classify_linux_handler(id, None, &exe).1),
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
    fn extracts_mrpack_file_only_when_existing_and_strict_extension() {
        let tmp = tempfile::tempdir().unwrap();
        let mrpack = tmp.path().join("cool-pack.MRPACK");
        let zip = tmp.path().join("archive.zip");
        let preset_zip = tmp.path().join("my-preset.mcpreset.zip");
        let missing = tmp.path().join("missing.mrpack");
        std::fs::write(&mrpack, b"dummy").unwrap();
        std::fs::write(&zip, b"dummy").unwrap();
        std::fs::write(&preset_zip, b"dummy").unwrap();

        assert!(!is_mrpack_extension(&zip));
        assert!(!is_mrpack_extension(&preset_zip));
        assert!(is_mrpack_extension(&mrpack));

        assert!(extract_modpack_file_from_args([
            zip.to_string_lossy().into_owned(),
            preset_zip.to_string_lossy().into_owned(),
            missing.to_string_lossy().into_owned(),
        ])
        .is_none());

        let found = extract_modpack_file_from_args_with_cwd(
            ["--flag".into(), "cool-pack.MRPACK".into()],
            Some(tmp.path()),
        )
        .expect("should resolve existing relative .mrpack");
        assert!(is_mrpack_extension(&found));

        let payload = extract_launch_payload_from_args([
            zip.to_string_lossy().into_owned(),
            mrpack.to_string_lossy().into_owned(),
        ]);
        assert!(matches!(payload, Some(LaunchPayload::ModpackFile(_))));

        let deep_payload = extract_launch_payload_from_args([
            "modrinth://version/abc".into(),
            mrpack.to_string_lossy().into_owned(),
        ]);
        assert_eq!(
            deep_payload,
            Some(LaunchPayload::DeepLink("modrinth://version/abc".into()))
        );

        // Local file:// URIs (passed by Linux desktop environments via `%u`) must resolve cleanly.
        let spaced = tmp.path().join("my cool pack.mrpack");
        std::fs::write(&spaced, b"dummy").unwrap();
        let spaced_raw = display_path(&spaced).replace('\\', "/");
        let url_path = if spaced_raw.starts_with('/') {
            spaced_raw
        } else {
            format!("/{spaced_raw}")
        };
        let encoded_url = format!("file://{url_path}", url_path = url_path.replace(' ', "%20"));
        let from_url = extract_modpack_file_from_args([encoded_url])
            .expect("should resolve percent-encoded local file:// .mrpack URL");
        assert!(is_mrpack_extension(&from_url));
        let localhost_url = format!(
            "file://localhost{}",
            url_path.replace(' ', "%20")
        );
        assert!(extract_modpack_file_from_args([localhost_url]).is_some());
        assert!(decode_local_file_url("file://remote.example/share/pack.mrpack").is_none());
        assert!(decode_local_file_url("file:///tmp/%00bad.mrpack").is_none());
        let zip_raw = display_path(&zip).replace('\\', "/");
        let zip_url_path = if zip_raw.starts_with('/') {
            zip_raw
        } else {
            format!("/{zip_raw}")
        };
        assert!(extract_modpack_file_from_args([format!("file://{zip_url_path}")]).is_none());
    }

    #[test]
    fn linux_xdg_desktop_entry_and_classification_helpers_work() {
        assert_eq!(
            linux_xdg::mime_for_target("modrinth"),
            Some("x-scheme-handler/modrinth")
        );
        assert_eq!(
            linux_xdg::mime_for_target("curseforge"),
            Some("x-scheme-handler/curseforge")
        );
        assert_eq!(
            linux_xdg::mime_for_target("mrpack"),
            Some("application/x-modrinth-modpack+zip")
        );
        assert_eq!(linux_xdg::mime_for_target("zip"), None);

        let exe = "/home/alex/My Apps/CraftShelf";
        let rendered = linux_xdg::render_desktop_entry(
            exe,
            &[
                "x-scheme-handler/modrinth".into(),
                "application/x-modrinth-modpack+zip".into(),
            ],
        );
        assert_eq!(linux_xdg::parse_desktop_exec(&rendered).as_deref(), Some(exe));
        assert_eq!(
            linux_xdg::parse_desktop_mime_types(&rendered),
            vec![
                "application/x-modrinth-modpack+zip".to_string(),
                "x-scheme-handler/modrinth".to_string()
            ]
        );
        assert_eq!(
            linux_xdg::classify_linux_handler("craftshelf-handler.desktop", Some(exe), exe),
            ("registered_current", Some("CraftShelf".into()))
        );
        assert_eq!(
            linux_xdg::classify_linux_handler(
                "craftshelf-handler.desktop",
                Some("/old/CraftShelf"),
                exe
            ),
            ("registered_stale", Some("CraftShelf".into()))
        );
        assert_eq!(
            linux_xdg::classify_linux_handler("modrinth-app.desktop", None, exe),
            ("owned_by_other", Some("Modrinth App".into()))
        );
        assert_eq!(
            linux_xdg::classify_linux_handler("", None, exe),
            ("unregistered", None)
        );
        assert!(linux_xdg::mrpack_mime_xml().contains("*.mrpack"));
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
