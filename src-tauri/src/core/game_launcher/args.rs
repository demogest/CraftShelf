use super::rules::{arch_bits, rules_for_arch};
use super::LaunchAuthContext;
use crate::core::version_scanner::{safe_join_under, validate_version_id};
use crate::error::{AppError, AppResult};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

fn is_jpms_module_spec(arg: &str) -> bool {
    if arg.is_empty() || arg.starts_with('-') {
        return false;
    }
    let Some((lhs, target)) = arg.split_once('=') else {
        return false;
    };
    let Some((module, pkg)) = lhs.split_once('/') else {
        return false;
    };
    if module.is_empty() || pkg.is_empty() || target.is_empty() {
        return false;
    }
    let valid_ident = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    let valid_target = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b','))
    };
    valid_ident(module) && valid_ident(pkg) && valid_target(target)
}

/// Auto-repair orphaned JPMS module flags (`<module>/<pkg>=<target>` missing their preceding
/// `--add-opens` / `--add-exports` / `--add-reads`) left behind by older buggy version.json merges.
pub fn repair_orphaned_jpms_args(args: Vec<String>) -> Vec<String> {
    let mut repaired = Vec::with_capacity(args.len());
    let mut last_jpms_flag: &str = "--add-opens";

    for arg in args {
        match arg.as_str() {
            "--add-opens" => last_jpms_flag = "--add-opens",
            "--add-exports" => last_jpms_flag = "--add-exports",
            "--add-reads" => last_jpms_flag = "--add-reads",
            _ => {
                if is_jpms_module_spec(&arg) {
                    let prev_is_jpms_flag = matches!(
                        repaired.last().map(String::as_str),
                        Some("--add-opens" | "--add-exports" | "--add-reads")
                    );
                    if !prev_is_jpms_flag {
                        repaired.push(last_jpms_flag.to_string());
                    }
                }
            }
        }
        repaired.push(arg);
    }

    repaired
}

fn expand_arg_items(
    items: &[Value],
    vars: &HashMap<&str, String>,
    has_custom_resolution: bool,
    arch: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Value::String(s) => out.push(substitute_vars(s, vars)),
            Value::Object(map) => {
                let rules = map
                    .get("rules")
                    .and_then(|r| r.as_array())
                    .map(|v| v.as_slice());
                if !rules_for_arch(rules, has_custom_resolution, arch) {
                    continue;
                }
                match map.get("value") {
                    Some(Value::String(s)) => out.push(substitute_vars(s, vars)),
                    Some(Value::Array(arr)) => {
                        for v in arr {
                            if let Some(s) = v.as_str() {
                                out.push(substitute_vars(s, vars));
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

fn substitute_vars(template: &str, vars: &HashMap<&str, String>) -> String {
    let mut result = template.to_string();
    for (k, v) in vars {
        let needle = format!("${{{k}}}");
        if result.contains(&needle) {
            result = result.replace(&needle, v);
        }
    }
    result
}

pub fn build_jvm_and_game_args(
    doc: &Value,
    root: &Path,
    ver_dir: &Path,
    version_id: &str,
    game_dir: &Path,
    natives_dir: &Path,
    classpath_str: &str,
    player_name: &str,
    player_uuid: &str,
    max_memory_mb: u32,
    min_memory_mb: u32,
    window_width: u32,
    window_height: u32,
    extra_jvm_args: &str,
) -> AppResult<(String, Vec<String>)> {
    let auth = LaunchAuthContext::offline(player_name, player_uuid);
    build_jvm_and_game_args_with_auth(
        doc,
        root,
        ver_dir,
        version_id,
        game_dir,
        natives_dir,
        classpath_str,
        &auth,
        max_memory_mb,
        min_memory_mb,
        window_width,
        window_height,
        extra_jvm_args,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_jvm_and_game_args_with_auth(
    doc: &Value,
    root: &Path,
    ver_dir: &Path,
    version_id: &str,
    game_dir: &Path,
    natives_dir: &Path,
    classpath_str: &str,
    auth: &LaunchAuthContext,
    max_memory_mb: u32,
    min_memory_mb: u32,
    window_width: u32,
    window_height: u32,
    extra_jvm_args: &str,
) -> AppResult<(String, Vec<String>)> {
    build_for_arch(
        doc,
        root,
        ver_dir,
        version_id,
        game_dir,
        natives_dir,
        classpath_str,
        auth,
        max_memory_mb,
        min_memory_mb,
        window_width,
        window_height,
        extra_jvm_args,
        std::env::consts::ARCH,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_for_arch(
    doc: &Value,
    root: &Path,
    ver_dir: &Path,
    version_id: &str,
    game_dir: &Path,
    natives_dir: &Path,
    classpath_str: &str,
    auth: &LaunchAuthContext,
    max_memory_mb: u32,
    min_memory_mb: u32,
    window_width: u32,
    window_height: u32,
    extra_jvm_args: &str,
    arch: &str,
) -> AppResult<(String, Vec<String>)> {
    let main_class = doc
        .get("mainClass")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::Other("版本 JSON 缺少 mainClass 字段".into()))?
        .to_string();

    validate_version_id(version_id)?;
    let assets_dir = safe_join_under(root, "assets")?;
    let libraries_dir = safe_join_under(root, "libraries")?;
    let assets_index_name = doc
        .get("assetIndex")
        .and_then(|a| a.get("id"))
        .and_then(|v| v.as_str())
        .or_else(|| doc.get("assets").and_then(|v| v.as_str()))
        .unwrap_or("legacy")
        .to_string();
    validate_version_id(&assets_index_name)?;
    let version_type = doc
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("release")
        .to_string();
    let cp_sep = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", auth.player_name.clone());
    vars.insert("arch", arch_bits(arch).into());
    vars.insert("version_name", version_id.to_string());
    vars.insert("game_directory", game_dir.to_string_lossy().to_string());
    vars.insert("assets_root", assets_dir.to_string_lossy().to_string());
    vars.insert("game_assets", assets_dir.to_string_lossy().to_string());
    vars.insert("assets_index_name", assets_index_name);
    vars.insert("auth_uuid", auth.uuid_arg.clone());
    vars.insert("auth_access_token", auth.access_token.clone());
    vars.insert("auth_session", auth.auth_session.clone());
    vars.insert("user_type", auth.user_type.clone());
    vars.insert("version_type", version_type);
    vars.insert("user_properties", "{}".to_string());
    vars.insert("clientid", auth.client_id.clone());
    vars.insert("auth_xuid", auth.xuid.clone());
    vars.insert(
        "natives_directory",
        natives_dir.to_string_lossy().to_string(),
    );
    vars.insert("launcher_name", "CraftShelf".to_string());
    vars.insert(
        "launcher_version",
        crate::core::app_config::APP_VERSION.to_string(),
    );
    vars.insert("classpath", classpath_str.to_string());
    vars.insert(
        "library_directory",
        libraries_dir.to_string_lossy().to_string(),
    );
    vars.insert("classpath_separator", cp_sep.to_string());
    vars.insert("resolution_width", window_width.to_string());
    vars.insert("resolution_height", window_height.to_string());

    let _ = ver_dir;
    let has_custom_res = window_width > 0 && window_height > 0;

    let mut args: Vec<String> = vec![
        format!("-Xms{min_memory_mb}M"),
        format!("-Xmx{max_memory_mb}M"),
        "-XX:+UseG1GC".to_string(),
        "-XX:-UseAdaptiveSizePolicy".to_string(),
        "-XX:-OmitStackTraceInFastThrow".to_string(),
        "-Dfile.encoding=UTF-8".to_string(),
        "-Dstdout.encoding=UTF-8".to_string(),
        "-Dstderr.encoding=UTF-8".to_string(),
    ];

    args.extend(split_arguments(extra_jvm_args)?);

    // JVM arguments from version.json (or standard fallback for legacy pre-1.13 versions)
    if let Some(jvm_items) = doc
        .get("arguments")
        .and_then(|a| a.get("jvm"))
        .and_then(|v| v.as_array())
    {
        let expanded =
            repair_orphaned_jpms_args(expand_arg_items(jvm_items, &vars, has_custom_res, arch));
        let has_cp = expanded.iter().any(|a| a == "-cp" || a == "-classpath");
        let has_lib_path = expanded
            .iter()
            .any(|a| a.starts_with("-Djava.library.path="));
        if !has_lib_path {
            args.push(format!(
                "-Djava.library.path={}",
                natives_dir.to_string_lossy()
            ));
        }
        args.extend(expanded);
        if !has_cp {
            args.push("-cp".to_string());
            args.push(classpath_str.to_string());
        }
    } else {
        args.push(format!(
            "-Djava.library.path={}",
            natives_dir.to_string_lossy()
        ));
        args.push("-Dminecraft.launcher.brand=CraftShelf".to_string());
        args.push(format!(
            "-Dminecraft.launcher.version={}",
            crate::core::app_config::APP_VERSION
        ));
        args.push("-cp".to_string());
        args.push(classpath_str.to_string());
    }

    args.extend_from_slice(&auth.agent_args);
    args.push(main_class.clone());

    // Game arguments
    if let Some(game_items) = doc
        .get("arguments")
        .and_then(|a| a.get("game"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        args.extend(expand_arg_items(game_items, &vars, has_custom_res, arch));
    } else if let Some(mc_args) = doc.get("minecraftArguments").and_then(|v| v.as_str()) {
        for tok in split_arguments(mc_args)? {
            args.push(substitute_vars(&tok, &vars));
        }
        if has_custom_res {
            args.push("--width".to_string());
            args.push(window_width.to_string());
            args.push("--height".to_string());
            args.push(window_height.to_string());
        }
    }

    Ok((main_class, args))
}

pub(super) fn split_arguments(raw: &str) -> AppResult<Vec<String>> {
    let mut chars = raw.chars().peekable();
    let mut quote = None;
    let mut started = false;
    let mut token = String::new();
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        if quote.is_none() && c.is_whitespace() {
            if started {
                out.push(std::mem::take(&mut token));
                started = false;
            }
            continue;
        }
        started = true;
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c == '\\'
            && quote != Some('\'')
            && chars
                .peek()
                .is_some_and(|&n| n == '"' || (quote.is_none() && (n == '\'' || n.is_whitespace())))
        {
            if let Some(n) = chars.next() {
                token.push(n);
            }
        } else {
            token.push(c);
        }
    }
    if quote.is_some() {
        return Err(AppError::InvalidInput("启动参数的引号未闭合".into()));
    }
    if started {
        out.push(token);
    }
    Ok(out)
}

pub(super) fn quote_java_argfile_token(arg: &str) -> String {
    let escaped = arg
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

pub(super) fn write_classpath_jar(path: &Path, entries: &[PathBuf]) -> AppResult<()> {
    let mut urls = Vec::new();
    for path in entries {
        let url = reqwest::Url::from_file_path(std::path::absolute(path)?)
            .map_err(|_| AppError::InvalidInput(format!("无效的类路径：{}", path.display())))?;
        urls.push(url.to_string());
    }
    let mut jar = zip::ZipWriter::new(File::create_new(path)?);
    jar.start_file(
        "META-INF/MANIFEST.MF",
        zip::write::SimpleFileOptions::default(),
    )?;
    jar.write_all(b"Manifest-Version: 1.0\r\n")?;
    let header = format!("Class-Path: {}", urls.join(" "));
    for (idx, chunk) in header.as_bytes().chunks(69).enumerate() {
        if idx > 0 {
            jar.write_all(b" ")?;
        }
        jar.write_all(chunk)?;
        jar.write_all(b"\r\n")?;
    }
    jar.write_all(b"\r\n")?;
    jar.finish()?;
    Ok(())
}
