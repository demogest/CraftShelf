use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallerPhase {
    Starting,
    ClientJar,
    Libraries,
    Processors,
}

pub(crate) struct ForgeInstallerProgressTracker {
    loader_kind: String,
    expected_libs: usize,
    expected_processors: usize,
    seen_libs: usize,
    seen_processors: usize,
    phase: InstallerPhase,
    current_pct: usize,
    current_label: String,
}

impl ForgeInstallerProgressTracker {
    pub(crate) fn new(
        loader_kind: &str,
        loader_ver: &str,
        expected_libs: usize,
        expected_processors: usize,
    ) -> Self {
        Self {
            loader_kind: loader_kind.to_string(),
            expected_libs: expected_libs.max(1),
            expected_processors: expected_processors.max(1),
            seen_libs: 0,
            seen_processors: 0,
            phase: InstallerPhase::Starting,
            current_pct: 10,
            current_label: format!("正在启动 {loader_kind} {loader_ver} 补丁安装器..."),
        }
    }

    pub(crate) fn count_installer_work(ip: &Value, profile: &Value) -> (usize, usize) {
        let mut lib_names = HashSet::new();
        for doc in [ip, profile] {
            if let Some(arr) = doc.get("libraries").and_then(Value::as_array) {
                for lib in arr {
                    if let Some(name) = lib.get("name").and_then(Value::as_str) {
                        lib_names.insert(name.to_string());
                    }
                }
            }
        }
        let processors = ip
            .get("processors")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|p| {
                        !p.get("sides")
                            .and_then(Value::as_array)
                            .is_some_and(|sides| !sides.iter().any(|s| s == "client"))
                    })
                    .count()
            })
            .unwrap_or(0);
        (lib_names.len().max(1), processors.max(1))
    }

    /// Returns `(pct, label, detail, is_major_transition)` for a line emitted by the Forge/NeoForge installer.
    pub(crate) fn on_line(&mut self, raw: &str) -> Option<(usize, String, Option<String>, bool)> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed
                .chars()
                .all(|c| matches!(c, '=' | '-' | '*' | '_' | ' '))
        {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower == "file exists: checksum validated." {
            return None;
        }

        let detail = Some(truncate_chars(trimmed, 140));
        let mut major = false;

        if lower.contains("downloading minecraft client")
            || lower.contains("considering minecraft client jar")
        {
            self.phase = InstallerPhase::ClientJar;
            self.current_pct = self.current_pct.max(12);
            self.current_label = "正在准备 Minecraft 客户端核心文件...".to_string();
            major = true;
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "considering library ") {
            self.phase = InstallerPhase::Libraries;
            self.seen_libs += 1;
            let denom = self.expected_libs.max(self.seen_libs).max(1);
            let lib_pct = 14 + ((self.seen_libs.saturating_mul(40)) / denom).min(40);
            self.current_pct = self.current_pct.max(lib_pct);
            let short = short_maven_artifact(rest);
            self.current_label = format!(
                "正在校验/准备补丁依赖库 ({}/{})：{short}",
                self.seen_libs, denom
            );
        } else if let Some(rest) =
            strip_prefix_ignore_ascii_case(trimmed, "downloading library from ")
        {
            self.phase = InstallerPhase::Libraries;
            let denom = self.expected_libs.max(self.seen_libs).max(1);
            let shown = self.seen_libs.max(1);
            let lib_pct = 14 + ((shown.saturating_mul(40)) / denom).min(40);
            self.current_pct = self.current_pct.max(lib_pct);
            let fname = rest
                .trim()
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("library");
            self.current_label = format!("正在联网下载补丁依赖库 ({shown}/{denom})：{fname}");
            major = true;
        } else if lower.contains("building processors") || lower.contains("running processors") {
            self.phase = InstallerPhase::Processors;
            self.current_pct = self.current_pct.max(55);
            self.current_label = format!(
                "正在准备执行 {} 补丁处理器（共 {} 项）...",
                self.loader_kind, self.expected_processors
            );
            major = true;
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "mainclass:")
            .or_else(|| strip_prefix_ignore_ascii_case(trimmed, "main class:"))
        {
            self.phase = InstallerPhase::Processors;
            self.seen_processors += 1;
            let denom = self.expected_processors.max(self.seen_processors).max(1);
            let proc_pct = 56 + (((self.seen_processors - 1).saturating_mul(36)) / denom).min(36);
            self.current_pct = self.current_pct.max(proc_pct);
            let friendly = friendly_processor_name(rest.trim());
            self.current_label = format!(
                "正在执行补丁处理器 ({}/{})：{friendly}",
                self.seen_processors, denom
            );
            major = true;
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "task:") {
            self.phase = InstallerPhase::Processors;
            let friendly = friendly_task_name(rest.trim());
            let denom = self.expected_processors.max(self.seen_processors).max(1);
            let shown = self.seen_processors.max(1);
            let proc_pct = 56 + ((shown.saturating_mul(36)) / denom).min(37);
            self.current_pct = self.current_pct.max(proc_pct);
            self.current_label = format!("正在执行补丁处理器 ({shown}/{denom})：{friendly}");
            major = true;
        } else if lower.starts_with("patching ")
            || lower.starts_with("splitting ")
            || lower.starts_with("remapping ")
            || lower.starts_with("extracting ")
        {
            if self.phase == InstallerPhase::Processors {
                self.current_pct = (self.current_pct + 1).min(94);
            }
        }

        Some((self.current_pct, self.current_label.clone(), detail, major))
    }

    pub(crate) fn heartbeat(&self, total_elapsed_secs: u64) -> (usize, String) {
        let elapsed_str = format_elapsed_short(total_elapsed_secs);
        (
            self.current_pct,
            format!(
                "{}（后台处理中 · 已运行 {elapsed_str}）",
                self.current_label
            ),
        )
    }
}

pub(super) fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

fn short_maven_artifact(coord: &str) -> String {
    let parts: Vec<&str> = coord.trim().split(':').collect();
    match parts.as_slice() {
        [_, artifact, version, ..] => format!("{artifact}-{version}"),
        _ => truncate_chars(coord.trim(), 48),
    }
}

fn friendly_processor_name(main_class: &str) -> String {
    let simple = main_class.rsplit('.').next().unwrap_or(main_class);
    match simple {
        "ConsoleTool" => "客户端资源与映射处理 (ConsoleTool)".to_string(),
        "BinaryPatcher" | "Patcher" => "应用二进制补丁 (BinaryPatcher)".to_string(),
        "JarSplitter" => "拆分客户端核心 JAR (JarSplitter)".to_string(),
        "SpecialSource" | "AutoRenamingTool" | "Main" => format!("重映射客户端类 ({simple})"),
        "FatJarExec" | "InstallerTools" => format!("构建补丁产物 ({simple})"),
        other => other.to_string(),
    }
}

fn friendly_task_name(task: &str) -> String {
    let upper = task.trim().to_ascii_uppercase();
    match upper.as_str() {
        "DOWNLOAD_MOJMAPS" => "下载 Mojang 官方映射表".to_string(),
        "MERGE_MAPPING" | "MERGE_MAPPINGS" => "合并混淆映射表".to_string(),
        "BINPATCH" | "APPLY_PATCHES" => "应用客户端二进制补丁".to_string(),
        "EXTRACT_CLIENT" | "BUNDLER_EXTRACT" | "EXTRACT_SERVER" => "提取客户端核心资源".to_string(),
        "SPLIT_CLIENT" => "拆分客户端 JAR".to_string(),
        "MCP_DATA" | "DECOMPILE" => "处理反混淆数据".to_string(),
        _ => task.trim().to_string(),
    }
}

fn format_elapsed_short(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}
