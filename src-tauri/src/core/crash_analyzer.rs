use super::launch_history::RecentChangesSummary;
use crate::models::PresetIssue;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const MAX_LINE: usize = 4096;
const MAX_TEXT: usize = 256 * 1024;
const MAX_EVIDENCE: usize = 6;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CrashArtifacts {
    pub crash_report: String,
    pub hs_err: String,
    pub latest_log: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CrashAnalysisInput {
    pub version_id: Option<String>,
    pub artifacts: CrashArtifacts,
    pub recent_logs: Vec<String>,
    pub preset_issues: Vec<PresetIssue>,
    #[serde(default)]
    pub recent_changes: Option<RecentChangesSummary>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashAnalysisReport {
    pub category: String,
    pub title: String,
    pub confidence: String,
    pub summary: String,
    pub suspect_mods: Vec<String>,
    pub evidence_lines: Vec<String>,
    pub suggestions: Vec<String>,
    pub version_id: Option<String>,
    pub sanitized_markdown: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent_changes: Option<RecentChangesSummary>,
}

// Mask everything after a credential label. Values can contain quotes, spaces,
// URL parameters and launcher-specific separators, sometimes all at once.
fn sanitize_line(line: &str) -> String {
    if line.len() > MAX_LINE {
        return "[已省略过长日志行]".into();
    }
    let lower = line.to_ascii_lowercase();
    let end = [
        "accesstoken",
        "access_token",
        "access-token",
        "access token",
        "bearer ",
        "bearer\t",
        "bearer:",
        "bearer=",
        "session=",
        "session:",
        "sessionid",
        "session id",
        "session_id",
        "session-id",
        "--session",
        "api-key",
        "apikey",
        "api_key",
        "api key",
        "$2a$",
        "$2b$",
        "$2y$",
    ]
    .iter()
    .filter_map(|marker| lower.find(marker))
    .min()
    .unwrap_or(line.len());

    let mut clean = String::new();
    let mut rest = &line[..end];
    while !rest.is_empty() {
        let normalized = &lower[end - rest.len()..end];
        if let Some(prefix) = [r"\users\", r"\\users\\", "/users/", "/home/"]
            .into_iter()
            .find(|p| normalized.starts_with(p))
        {
            clean.push_str("[用户目录]");
            rest = rest[prefix.len()..].trim_start_matches(['/', '\\']);
            rest = &rest[rest.find(['/', '\\', '"', '\t']).unwrap_or(rest.len())..];
            continue;
        }
        if rest.as_bytes()[0].is_ascii_hexdigit() {
            if let Some(n) = [36, 32].into_iter().find(|&n| {
                rest.get(..n)
                    .is_some_and(|s| uuid::Uuid::try_parse(s).is_ok())
            }) {
                clean.push_str("[UUID]");
                rest = &rest[n..];
                continue;
            }
        }
        if rest.starts_with(|c: char| c.is_ascii_hexdigit() || c == ':') {
            let len = rest
                .bytes()
                .take(64)
                .take_while(|b| b.is_ascii_hexdigit() || matches!(b, b'.' | b':'))
                .count();
            let candidate = rest[..len].trim_end_matches('.');
            let host = candidate
                .split_once(':')
                .filter(|(v, _)| v.contains('.'))
                .map_or(candidate, |(v, _)| v);
            if host.parse::<IpAddr>().is_ok() {
                clean.push_str("[IP]");
                rest = &rest[host.len()..];
                continue;
            }
        }
        let ch = rest.chars().next().unwrap();
        clean.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    if end < line.len() {
        clean.push_str("[凭据已隐藏]");
    }
    clean.truncate(clean.floor_char_boundary(MAX_LINE));
    clean
}

pub fn sanitize_log_text(raw: &str) -> String {
    let mut out = String::new();
    for (i, line) in raw.lines().enumerate() {
        let clean = sanitize_line(line);
        if out.len() + clean.len() + usize::from(i > 0) > MAX_TEXT {
            break;
        }
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&clean);
    }
    out
}

fn newest_file(dir: &Path, matches: fn(&str) -> bool, since: Option<i64>) -> Option<PathBuf> {
    if !dir.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            if !matches(name) {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let modified = meta.modified().ok()?;
            let millis = modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
            if since.is_some_and(|start| millis < start) {
                return None;
            }
            Some((modified, entry.path()))
        })
        .max()
        .map(|(_, path)| path)
}

fn read_artifact(path: &Path, tail: bool) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let offset = if tail {
        len.saturating_sub(MAX_TEXT as u64)
    } else {
        0
    };
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::new();
    file.take(MAX_TEXT as u64).read_to_end(&mut buf)?;
    // A partial first line may have lost its credential label.
    let start = if offset > 0 {
        buf.iter()
            .position(|&b| b == b'\n')
            .map_or(buf.len(), |i| i + 1)
    } else {
        0
    };
    Ok(sanitize_log_text(&String::from_utf8_lossy(&buf[start..])))
}

/// Missing or unreadable files should not prevent diagnosis from live output.
pub fn collect_crash_artifacts(game_dir: &Path, launched_at_ms: Option<i64>) -> CrashArtifacts {
    let read = |dir: &Path, matches: fn(&str) -> bool, tail| {
        newest_file(dir, matches, launched_at_ms)
            .and_then(|p| read_artifact(&p, tail).ok())
            .unwrap_or_default()
    };
    CrashArtifacts {
        crash_report: read(
            &game_dir.join("crash-reports"),
            |s| s.starts_with("crash-") && s.ends_with(".txt"),
            false,
        ),
        hs_err: read(
            game_dir,
            |s| s.starts_with("hs_err_pid") && s.ends_with(".log"),
            false,
        ),
        latest_log: read(&game_dir.join("logs"), |s| s == "latest.log", true),
    }
}

#[derive(PartialEq, Eq, Copy, Clone)]
enum Cause {
    Memory(&'static str),
    Java(Option<u8>),
    LegacyForge,
    Mixin,
    Conflict,
    Graphics,
    Duplicate,
    Loader,
    Dependency,
    Unknown,
}

impl Cause {
    fn advice(self) -> (&'static str, &'static str, String, Vec<&'static str>) {
        match self {
            Self::Memory(area) => (
                "memory",
                "JVM 内存不足",
                format!("JVM 无法继续分配内存（{area}）。"),
                vec![
                    match area {
                        "Metaspace" => {
                            "检查并移除过低的 -XX:MaxMetaspaceSize 限制，减少同时加载的模组。"
                        }
                        "Direct buffer memory" => {
                            "检查 -XX:MaxDirectMemorySize，为堆外内存留出系统空间。"
                        }
                        _ => "检查可用物理内存，在启动设置中适当增加最大堆内存（-Xmx）。",
                    },
                    "降低渲染距离，暂时停用高分辨率资源包后重试。",
                ],
            ),
            Self::Java(major) => (
                "java",
                "Java 版本不兼容",
                major.map_or_else(
                    || "当前运行环境无法加载所需的 Java 字节码。".into(),
                    |n| format!("报错中的字节码对应 Java {n}，当前运行环境或加载器可能不支持。"),
                ),
                vec![
                    "检查该版本实际使用的 Java 路径，选择与游戏和模组兼容的运行时。",
                    "若必须使用旧版 Java，请更换兼容的模组或加载器版本。",
                ],
            ),
            Self::LegacyForge => (
                "java",
                "旧版 Forge 可能与 Java 不兼容",
                "检测到 Minecraft 1.12 系列 Forge 与 Java 17 或更高版本的组合。".into(),
                vec!["为此游戏版本单独指定 Java 8，再尝试启动。"],
            ),
            Self::Mixin => (
                "mixin",
                "Mixin 注入失败",
                "注入目标或方法签名不匹配，可能与模组版本或多个模组修改同一处代码有关。".into(),
                vec![
                    "检查证据中注入配置所属模组的游戏版本和前置依赖。",
                    "在预设副本中逐一停用相关模组，重启验证。",
                ],
            ),
            Self::Conflict => (
                "mod_conflict",
                "模组兼容性警告",
                "预设中的模组明确声明互不兼容或不建议同时使用。".into(),
                vec!["查看证据中列出的模组，在预设副本中停用其中一个，或换用兼容版本后重试。"],
            ),
            Self::Graphics => (
                "graphics",
                "图形驱动或光影异常",
                "日志指向图形上下文、显卡驱动或着色器编译异常。".into(),
                vec![
                    "先关闭光影包，检查 Iris 或 OptiFine 与游戏的版本是否匹配。",
                    "更新显卡厂商驱动，确认游戏使用的 GPU 支持所需的 OpenGL 版本。",
                ],
            ),
            Self::Duplicate => (
                "duplicate_mod",
                "检测到重复模组",
                "多个文件可能提供了相同的模组 ID。".into(),
                vec!["核对预设和 mods 目录，同一模组只启用一个兼容版本。"],
            ),
            Self::Loader => (
                "loader_mismatch",
                "加载器不匹配",
                "模组声明的加载器与当前环境可能不兼容。".into(),
                vec!["核对 Fabric、Forge 或 NeoForge 类型，换用对应加载器的模组文件。"],
            ),
            Self::Dependency => (
                "dependency",
                "前置依赖或版本冲突",
                "加载器或预设检查提示模组无法加载，可能缺少必需前置或版本超出要求。".into(),
                vec![
                    "根据证据中的模组 ID 和版本范围补齐必需前置。",
                    "核对 Minecraft、加载器和已安装依赖的版本，调整后重新启动。",
                ],
            ),
            Self::Unknown => (
                "unknown",
                "暂时无法确定原因",
                "现有证据不足以定位崩溃原因。".into(),
                vec![
                    "确认游戏目录和启动时间，复现后检查最新崩溃报告中的 Caused by。",
                    "保留原预设，在副本中分批停用近期新增的模组并重试。",
                ],
            ),
        }
    }
}

fn contains_any(line: &str, markers: &[&str]) -> bool {
    markers.iter().any(|m| line.contains(m))
}

fn number_after(line: &str, markers: &[&str]) -> Option<u8> {
    markers.iter().find_map(|marker| {
        let (_, tail) = line.split_once(marker)?;
        tail.trim_start_matches([' ', ':', '"', '='])
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    })
}

// Specific root causes take precedence over generic loader exceptions.
fn classify(line: &str) -> Option<(Cause, u8)> {
    use Cause::*;
    if line.contains("outofmemoryerror") {
        let area = ["Java heap space", "Metaspace", "Direct buffer memory"]
            .into_iter()
            .find(|s| line.contains(&s.to_ascii_lowercase()))
            .unwrap_or("OutOfMemoryError");
        return Some((Memory(area), 6));
    }
    if contains_any(
        line,
        &[
            "unsupportedclassversionerror",
            "unsupported class file",
            "compiled by a more recent version",
        ],
    ) || line.starts_with("class file version ")
    {
        let java = number_after(line, &["class file version", "class file major version"])
            .and_then(|major| major.checked_sub(44))
            .filter(|n| *n >= 8);
        return Some((Java(java), 5));
    }
    if !line.contains("no duplicate")
        && contains_any(
            line,
            &[
                "duplicatemodsfoundexception",
                "duplicatemodexception",
                "duplicatemodsexception",
                "duplicate mods",
                "duplicate mod id",
                "duplicate mod:",
                "duplicate mandatory mods",
            ],
        )
    {
        return Some((Duplicate, 5));
    }
    if contains_any(
        line,
        &[
            "loader mismatch",
            "wrong loader",
            "incompatible mod loader",
            "not a valid mod file for",
            "cannot be loaded by",
            "not a forge mod",
            "not a fabric mod",
            "not a neoforge mod",
        ],
    ) {
        return Some((Loader, 5));
    }
    if contains_any(
        line,
        &[
            "mixinapplyerror",
            "mixintransformererror",
            "invalidinjectionexception",
            "mixin apply failed",
        ],
    ) || (contains_any(line, &["mixin apply for mod", "mixin transformation of"])
        && line.contains("fail"))
    {
        return Some((Mixin, 4));
    }
    if line.contains("glfw error")
        || (line.contains("shader")
            && contains_any(line, &["compil", "link"])
            && contains_any(line, &["error", "fail", "could not"]))
    {
        return Some((Graphics, 4));
    }
    if contains_any(
        line,
        &[
            "missing dependency",
            "missing dependencies",
            "missing mandatory",
            "missing or unsupported mandatory",
            "missing required mod",
            "missingmodsexception",
            "incompatible mods found",
            "wrong version is present",
        ],
    ) || (line.contains(" requires ")
        && contains_any(line, &["mod ", "missing", "not installed", "version "]))
    {
        return Some((Dependency, 4));
    }
    if contains_any(line, &["modresolutionexception", "modloadingexception"]) {
        return Some((Dependency, 2));
    }
    if line.contains("opengl error") {
        return Some((Graphics, 2));
    }
    None
}

fn mixin_id(line: &str) -> Option<&str> {
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    for marker in ["from mod ", "mixin apply for mod "] {
        if let Some((_, tail)) = line.split_once(marker) {
            let id = tail
                .trim_start_matches(['\'', '"'])
                .split(|c| !valid(c))
                .next()?;
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    line.split(|c| !valid(c) && c != '.').find_map(|token| {
        let stem = token.strip_suffix(".json")?;
        let id = stem
            .strip_suffix(".mixins")
            .or_else(|| stem.strip_suffix(".mixin"))
            .or_else(|| stem.strip_prefix("mixins."))
            .or_else(|| stem.strip_prefix("mixin."))?;
        (!id.is_empty() && id.chars().all(valid)).then_some(id)
    })
}

struct Finding {
    cause: Cause,
    priority: u8,
    evidence: Vec<String>,
    suspects: Vec<String>,
}

impl Finding {
    fn record(&mut self, cause: Cause, priority: u8, source: &str, line: &str) {
        if priority > self.priority {
            self.cause = cause;
            self.priority = priority;
            self.evidence.clear();
            self.suspects.clear();
        }
        if self.cause != cause || self.evidence.len() >= MAX_EVIDENCE {
            return;
        }
        let entry = format!("[{source}] {}", line.trim());
        if self.evidence.contains(&entry) {
            return;
        }
        if cause == Cause::Mixin {
            if let Some(id) = mixin_id(&line.to_ascii_lowercase()) {
                if !self.suspects.iter().any(|s| s == id) {
                    self.suspects.push(id.to_owned());
                }
            }
        }
        self.evidence.push(entry);
    }

    fn scan(&mut self, source: &str, text: &str, version: &str) {
        let mut violation = None;
        let mut forge = version.contains("forge").then_some(version);
        let mut legacy = version.starts_with("1.12").then_some(version);
        let mut context = None;
        let mut java = None;
        for (index, line) in text.lines().enumerate() {
            let lower = line.to_ascii_lowercase();
            if lower.contains("exception_access_violation") {
                violation = Some((index, line));
            }
            if let Some((at, err)) = violation {
                if index <= at + 8
                    && contains_any(&lower, &["nvoglv64.dll", "atio6axx.dll", "ig75icd64.dll"])
                {
                    self.record(Cause::Graphics, 6, source, err);
                    self.record(Cause::Graphics, 6, source, line);
                }
                if lower.contains("dynamic libraries") || lower.contains("jvm.dll") {
                    violation = None;
                }
            }
            if let Some((cause, priority)) = classify(&lower) {
                self.record(cause, priority, source, line);
                context = Some((index, cause));
            } else if let Some((_, cause)) = context.filter(|(at, _)| index <= at + 2) {
                let relevant = match cause {
                    Cause::Mixin => mixin_id(&lower).is_some() && !lower.contains("loaded "),
                    Cause::Dependency => contains_any(
                        &lower,
                        &[
                            "requested by:",
                            "mod id:",
                            "expected range:",
                            "actual version:",
                        ],
                    ),
                    _ => false,
                };
                if relevant {
                    self.record(cause, 0, source, line);
                }
            } else if contains_any(&lower, &["error", "exception", "fatal", "exit code"]) {
                self.record(Cause::Unknown, 0, source, line);
            }
            if lower.contains("forge") && !lower.contains("neoforge") {
                forge = Some(line);
            }
            if contains_any(&lower, &["minecraft version", "minecraft 1.12", "forge"])
                && lower
                    .split(|c: char| !c.is_ascii_digit() && c != '.')
                    .any(|s| s == "1.12" || s.starts_with("1.12."))
            {
                legacy = Some(line);
            }
            if number_after(
                &lower,
                &["java version", "java ", "java.version", "openjdk version"],
            )
            .is_some_and(|n| n >= 17)
            {
                java = Some(line);
            }
        }
        if let (Some(runtime), Some(loader), Some(mc)) = (java, forge, legacy) {
            for evidence in [mc, loader, runtime] {
                self.record(Cause::LegacyForge, 3, source, evidence);
            }
        }
    }
}

// Traverse newest first so a long launch log cannot crowd out the actual failure.
fn recent_tail(lines: &[String]) -> String {
    let mut bytes = 0;
    let mut tail = Vec::new();
    for line in lines.iter().rev().flat_map(|s| s.lines().rev()) {
        let clean = sanitize_line(line);
        bytes += clean.len() + 1;
        if bytes > MAX_TEXT {
            break;
        }
        tail.push(clean);
    }
    tail.reverse();
    tail.join("\n")
}

pub fn analyze_crash(input: CrashAnalysisInput) -> CrashAnalysisReport {
    let version_id = input.version_id.as_deref().map(sanitize_line);
    let version = version_id
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut finding = Finding {
        cause: Cause::Unknown,
        priority: 0,
        evidence: Vec::new(),
        suspects: Vec::new(),
    };
    let files = input.artifacts;
    for (source, raw) in [
        ("崩溃报告", files.crash_report),
        ("hs_err", files.hs_err),
        ("latest.log", files.latest_log),
    ] {
        finding.scan(source, &sanitize_log_text(&raw), &version);
    }
    finding.scan("实时日志", &recent_tail(&input.recent_logs), &version);
    for issue in input.preset_issues {
        let cause = match issue.kind.as_str() {
            "missing_dependency" | "version_conflict" => Cause::Dependency,
            "duplicate_mod_id" => Cause::Duplicate,
            "mod_conflict" | "mod_discouraged" => Cause::Conflict,
            "loader_mismatch" => Cause::Loader,
            _ => continue,
        };
        finding.record(cause, 1, "预设检查", &sanitize_line(&issue.message));
    }
    let (category, title, summary, suggestions) = finding.cause.advice();
    let confidence = match finding.priority {
        0 => "low",
        1..=3 => "medium",
        _ => "high",
    };
    let mut suggestions: Vec<String> = suggestions.into_iter().map(String::from).collect();
    if let Some(changes) = &input.recent_changes {
        let mods = changes
            .added_mods
            .iter()
            .chain(&changes.updated_mods)
            .take(5)
            .map(|m| {
                sanitize_line(if m.name.is_empty() {
                    &m.mod_id
                } else {
                    &m.name
                })
            })
            .collect::<Vec<_>>();
        if !mods.is_empty() {
            suggestions.push(format!(
                "在预设副本中逐一停用上次成功启动后新增或更新的模组（{}），每次重启验证。",
                mods.join("、")
            ));
        }
        if !changes.changed_configs.is_empty() {
            let files = changes
                .changed_configs
                .iter()
                .take(3)
                .map(|s| sanitize_line(s))
                .collect::<Vec<_>>();
            suggestions.push(format!(
                "备份后逐一还原近期变动的配置（{}），重启验证。",
                files.join("、")
            ));
        }
        if !mods.is_empty()
            || !changes.changed_configs.is_empty()
            || !changes.removed_mods.is_empty()
            || !changes.toggled_mods.is_empty()
        {
            if let Some(id) = &changes.recommended_snapshot_id {
                let label = changes
                    .recommended_snapshot_label
                    .as_deref()
                    .map(sanitize_line)
                    .unwrap_or_default();
                suggestions.push(format!(
                    "核对快照内容并备份当前预设后，尝试回滚到快照「{label}」（{id}）。"
                ));
            }
        }
    }
    let mut report = CrashAnalysisReport {
        category: category.into(),
        title: title.into(),
        summary,
        confidence: confidence.into(),
        evidence_lines: finding.evidence,
        suspect_mods: finding.suspects,
        suggestions,
        recent_changes: input.recent_changes,
        version_id,
        sanitized_markdown: String::new(),
    };
    report.sanitized_markdown = build_sanitized_report(&report);
    report
}

pub fn build_sanitized_report(report: &CrashAnalysisReport) -> String {
    let confidence = match report.confidence.as_str() {
        "high" => "高",
        "medium" => "中",
        _ => "低",
    };
    let mut md = format!(
        "# CraftShelf 崩溃诊断（已脱敏）\n\n## {}\n\n可信度：{confidence}\n\n{}\n",
        report.title, report.summary
    );
    if let Some(id) = &report.version_id {
        md.push_str(&format!("\n游戏版本：{id}\n"));
    }
    if !report.suspect_mods.is_empty() {
        md.push_str(&format!("\n嫌疑模组：{}\n", report.suspect_mods.join("、")));
    }
    if !report.evidence_lines.is_empty() {
        md.push_str("\n## 关键证据\n\n");
        for line in &report.evidence_lines {
            md.push_str(&format!("    {line}\n"));
        }
    }
    if let Some(changes) = &report.recent_changes {
        md.push_str(&format!(
            "\n## 上次成功启动后的变更\n\n新增模组 {} 个，移除 {} 个，更新 {} 个，切换启用状态 {} 个，配置变动 {} 项。\n",
            changes.added_mods.len(), changes.removed_mods.len(), changes.updated_mods.len(),
            changes.toggled_mods.len(), changes.changed_configs.len()
        ));
    }
    md.push_str("\n## 修复建议\n\n");
    for advice in &report.suggestions {
        md.push_str(&format!("- {advice}\n"));
    }
    sanitize_log_text(&md)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, UNIX_EPOCH};

    fn diagnose(log: &str) -> CrashAnalysisReport {
        analyze_crash(CrashAnalysisInput {
            recent_logs: vec![log.into()],
            ..Default::default()
        })
    }

    #[test]
    fn hides_credentials_in_commands_headers_json_and_urls() {
        for line in [
            "--accessToken secret",
            "--accessToken=secret",
            "AccessToken: secret",
            r#"{"access_token": "secret"}"#,
            "authorization: Bearer secret.123",
            "Session ID is token:secret:abc",
            "sessionId=secret",
            "--session secret",
            "session=secret",
            "Authorization: Bearer: secret",
            "Cookie: session_id=secret",
            "X-API-Key: secret",
            "curseforgeApiKey=secret",
            "CurseForge API Key: secret",
            "$2a$10$secret",
            "api_key=secret",
        ] {
            assert!(!sanitize_log_text(line).contains("secret"), "{line}");
        }
    }

    #[test]
    fn hides_home_directories_ips_and_both_uuid_forms() {
        for value in [
            r"C:\Users\Alice Smith\mods",
            r"D:\\Users\\Alice\\mods",
            "C:/users/Alice/mods",
            "/home/Alice/mods",
            "/Users/Alice/mods",
            "192.168.1.100:25565",
            r"C:\Users\Alice'Smith\mods",
            "[2001:db8::dead:beef]:443",
            "12345678-1234-1234-1234-123456789abc",
            "12345678123412341234123456789abc",
        ] {
            let clean = sanitize_log_text(&format!("Error {value}"));
            for private in ["Alice", "Smith", "192.168", "db8", "12345678"] {
                assert!(!clean.contains(private), "{clean}");
            }
            assert!(clean.contains("Error"));
            assert_eq!(sanitize_log_text(&clean), clean);
        }
        assert_eq!(sanitize_log_text("Minecraft 1.20.1"), "Minecraft 1.20.1");
    }

    #[test]
    fn limits_utf8_lines_and_total_bytes() {
        let text = sanitize_log_text(&format!("{}\n下一行", "模".repeat(100_000)));
        assert!(text.lines().next().unwrap().len() <= 4096);
        assert!(text.ends_with("下一行"));
        assert!(sanitize_log_text(&"日志\n".repeat(100_000)).len() <= 256 * 1024);
    }

    #[test]
    fn selects_newest_matching_files_and_skips_pre_launch_artifacts() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("crash-reports")).unwrap();
        fs::create_dir(root.join("logs")).unwrap();
        for (name, seconds, body) in [
            ("crash-reports/crash-z.txt", 120, "older"),
            ("crash-reports/crash-a.txt", 130, "newer"),
            ("crash-reports/ignored.txt", 140, "ignored"),
            ("hs_err_pid1.log", 80, "stale"),
            ("logs/latest.log", 130, "latest"),
        ] {
            let path = root.join(name);
            fs::write(&path, body).unwrap();
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
        }
        let files = collect_crash_artifacts(root, Some(100_000));
        assert_eq!(files.crash_report, "newer");
        assert_eq!(files.latest_log, "latest");
        assert!(files.hs_err.is_empty());
        assert_eq!(collect_crash_artifacts(root, None).hs_err, "stale");
        let files = collect_crash_artifacts(root, Some(200_000));
        assert!(files.latest_log.is_empty() && files.crash_report.is_empty());
    }

    #[test]
    fn reads_bounded_log_tail_without_leaking_split_tokens() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("logs")).unwrap();
        let body = format!(
            "--accessToken {}\nGLFW error 65542",
            "secret".repeat(100_000)
        );
        fs::write(temp.path().join("logs/latest.log"), body).unwrap();
        let files = collect_crash_artifacts(temp.path(), None);
        assert!(!files.latest_log.contains("secret"));
        assert!(files.latest_log.ends_with("65542"));
    }

    #[test]
    fn recognizes_loader_resolution_failures_and_version_ranges() {
        for line in [
            "net.fabricmc.loader.impl.discovery.ModResolutionException",
            "net.minecraftforge.fml.ModLoadingException: missing mods",
            "NeoForge missing dependency: curios",
            "Missing or unsupported mandatory dependencies:",
            "Mod 'A' (a) requires version >=2 of B, but only the wrong version is present!",
        ] {
            let r = diagnose(line);
            assert_eq!(r.category, "dependency", "{line}");
            assert!(r.evidence_lines.iter().any(|l| l.contains(line)));
            assert!(!r.suggestions.is_empty());
        }
    }

    #[test]
    fn attributes_mixin_only_from_failure_context() {
        for line in [
            "MixinApplyError: sodium.mixins.json:WorldMixin",
            "MixinTransformerError\nMixin apply failed mixins.sodium.json:Renderer",
            "InvalidInjectionException: injection failed from mod sodium",
        ] {
            let r = diagnose(&format!("Loaded innocent.mixins.json\n{line}"));
            assert_eq!(r.category, "mixin");
            assert_eq!(r.suspect_mods, ["sodium"]);
        }
    }

    #[test]
    fn maps_required_bytecode_not_max_supported_version() {
        for (major, java) in [(52, 8), (61, 17), (65, 21)] {
            let r = diagnose(&format!("UnsupportedClassVersionError: demo (class file version {major}.0), recognizes class file versions up to 51.0"));
            assert_eq!(r.category, "java");
            assert!(r.summary.contains(&format!("Java {java}")), "{}", r.summary);
        }
        assert_eq!(diagnose("UnsupportedClassVersionError").category, "java");
        assert_eq!(
            diagnose("Unsupported class file major version 65").category,
            "java"
        );
    }

    #[test]
    fn legacy_forge_requires_both_version_and_modern_runtime() {
        let r = analyze_crash(CrashAnalysisInput {
            version_id: Some("1.12.2-forge-14.23".into()),
            recent_logs: vec!["Java Version: 17.0.8".into()],
            ..Default::default()
        });
        assert_eq!(r.category, "java");
        assert!(r.suggestions.join(" ").contains("Java 8"));
        assert_eq!(diagnose("Forge 1.12.2 on Java 8").category, "unknown");
    }

    #[test]
    fn explicit_memory_errors_outrank_wrappers() {
        for area in ["Java heap space", "Metaspace", "Direct buffer memory"] {
            let r = diagnose(&format!(
                "ModLoadingException\nCaused by: java.lang.OutOfMemoryError: {area}"
            ));
            assert_eq!(r.category, "memory");
            assert_eq!(r.confidence, "high");
            assert!(r.evidence_lines.iter().any(|l| l.contains(area)));
            assert!(r.summary.contains(area));
        }
    }

    #[test]
    fn identifies_graphics_failures_without_blaming_loaded_drivers() {
        for dll in ["nvoglv64.dll", "atio6axx.dll", "ig75icd64.dll"] {
            let r = analyze_crash(CrashAnalysisInput {
                artifacts: CrashArtifacts {
                    hs_err: format!(
                        "# EXCEPTION_ACCESS_VIOLATION\n# Problematic frame:\n# C  [{dll}+0x42]"
                    ),
                    ..Default::default()
                },
                ..Default::default()
            });
            assert_eq!(r.category, "graphics");
            assert!(r.evidence_lines.join(" ").contains(dll));
        }
        for line in [
            "GLFW error 65542",
            "OpenGL error 1285",
            "[Iris] Shader compilation failed",
            "OptiFine shader compile error",
        ] {
            assert_eq!(diagnose(line).category, "graphics", "{line}");
        }
        assert_eq!(
            diagnose("EXCEPTION_ACCESS_VIOLATION\n# C [jvm.dll]\nDynamic libraries:\nnvoglv64.dll")
                .category,
            "unknown"
        );
    }

    #[test]
    fn distinguishes_duplicates_wrong_loader_and_unexplained_exit() {
        assert_eq!(
            diagnose("DuplicateModsFoundException").category,
            "duplicate_mod"
        );
        assert_eq!(diagnose("Duplicate mods found").category, "duplicate_mod");
        assert_eq!(
            diagnose("Mod foo is a Fabric mod and cannot be loaded by Forge").category,
            "loader_mismatch"
        );
        let r = diagnose("Loaded Iris, sodium.mixins.json\nExit code 1");
        assert_eq!(r.category, "unknown");
        assert_eq!(r.confidence, "low");
        assert!(r.suspect_mods.is_empty());
    }

    #[test]
    fn preset_hints_are_secondary_to_specific_runtime_evidence() {
        for (kind, category) in [
            ("version_conflict", "dependency"),
            ("missing_dependency", "dependency"),
            ("duplicate_mod_id", "duplicate_mod"),
            ("loader_mismatch", "loader_mismatch"),
            ("mod_conflict", "mod_conflict"),
            ("mod_discouraged", "mod_conflict"),
        ] {
            let input = || CrashAnalysisInput {
                preset_issues: vec![PresetIssue {
                    kind: kind.into(),
                    message: "检查 demo".into(),
                    severity: "warning".into(),
                    mod_hashes: vec![],
                }],
                ..Default::default()
            };
            let r = analyze_crash(input());
            assert_eq!(r.category, category);
            assert_eq!(r.confidence, "medium");
            assert!(r.evidence_lines.join(" ").contains("demo"));
            let r = analyze_crash(CrashAnalysisInput {
                artifacts: CrashArtifacts {
                    crash_report: "InvalidInjectionException".into(),
                    ..Default::default()
                },
                ..input()
            });
            assert_eq!(r.category, "mixin");
            assert!(r.suspect_mods.is_empty());
        }
    }

    #[test]
    fn recent_changes_suggest_checks_without_overriding_runtime_evidence() {
        let snapshot = uuid::Uuid::new_v4().to_string();
        let report = analyze_crash(CrashAnalysisInput {
            recent_logs: vec!["java.lang.OutOfMemoryError: Java heap space".into()],
            recent_changes: Some(RecentChangesSummary {
                added_mods: vec![crate::core::launch_history::ModChangeEntry {
                    name: "Demo Bearer secret".into(),
                    mod_id: "demo".into(),
                    old_hash: None,
                    new_hash: Some("privatehash".into()),
                    old_version: None,
                    new_version: Some("2".into()),
                }],
                changed_configs: vec!["config/demo.json".into()],
                recommended_snapshot_id: Some(snapshot.clone()),
                recommended_snapshot_label: Some("safe".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert_eq!(report.category, "memory");
        assert!(report.suggestions.join(" ").contains(&snapshot));
        let md = &report.sanitized_markdown;
        assert!(md.contains("Demo") && md.contains("config/demo.json") && md.contains("回滚"));
        assert!(md.contains("新增模组 1") && !md.contains(&snapshot));
        assert!(!md.contains("secret") && !md.contains("privatehash"));
        let input: CrashAnalysisInput = serde_json::from_str("{}").unwrap();
        assert!(input.recent_changes.is_none());
        assert!(serde_json::to_value(analyze_crash(input))
            .unwrap()
            .get("recentChanges")
            .is_none());
    }

    #[test]
    fn handles_context_on_adjacent_lines() {
        let r = diagnose("MixinApplyError: apply failed\nCaused by: mixins.lithium.json:WorldMixin from mod lithium");
        assert_eq!(r.suspect_mods, ["lithium"]);
        let r = diagnose("NeoForge: Missing or unsupported mandatory dependencies:\nMod ID: 'curios', Requested by: 'demo', Actual version: '[MISSING]'");
        assert!(r.evidence_lines.join(" ").contains("curios"));
        let r = diagnose("Minecraft Version: 1.12.2\nForge: 14.23.5.2859\nJava Version: 21.0.1");
        assert_eq!(r.category, "java");
    }

    #[test]
    fn ignores_success_messages_and_incidental_version_numbers() {
        for line in [
            "Mixin transformation of World completed",
            "No duplicate mods found",
            "INFO: running NeoForge 21.1.123 with Java 21",
            "INFO class file version 65.0",
        ] {
            assert_eq!(diagnose(line).category, "unknown", "{line}");
        }
    }

    #[test]
    fn keeps_most_recent_live_output_with_bounded_evidence() {
        let log = format!(
            "OutOfMemoryError: Metaspace\n{}{}",
            "loading\n".repeat(40000),
            "GLFW error 65542\n".repeat(100)
        );
        let r = diagnose(&log);
        assert_eq!(r.category, "graphics");
        assert_eq!(r.evidence_lines.len(), 1);
    }

    #[test]
    fn ipc_and_markdown_contain_only_sanitized_evidence() {
        let r = analyze_crash(CrashAnalysisInput {
            version_id: Some("/home/secret/game".into()),
            recent_logs: vec!["MixinApplyError: abc.mixins.json:Foo --accessToken secret".into()],
            ..Default::default()
        });
        let json = serde_json::to_value(&r).unwrap();
        assert!(!json.to_string().contains("secret"));
        assert_eq!(json["suspectMods"][0], "abc");
        let md = json["sanitizedMarkdown"].as_str().unwrap();
        assert!(md.contains("诊断") && md.contains("MixinApplyError") && md.contains("abc"));
        assert!(md.contains(&r.suggestions[0]));
    }
}
