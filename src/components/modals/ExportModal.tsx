import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Copy,
  Download,
  FileText,
  FolderOpen,
  HardDrive,
  Loader2,
  Package,
  Server,
  Share2,
  Wifi,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import type {
  ExportModpackFormat,
  ExportModpackResult,
  InstalledVersion,
  PresetSummary,
  VersionExportInspect,
} from "../../types";
import { formatBytes } from "../../utils/format";
import { Tooltip } from "../ui/Tooltip";

interface ExportModalProps {
  preset?: PresetSummary;
  version?: InstalledVersion;
  onClose: () => void;
}

const EXPORT_FORMATS: {
  id: ExportModpackFormat;
  title: string;
  ext: string;
  desc: string;
  supportsOnline: boolean;
}[] = [
  {
    id: "mrpack",
    title: "Modrinth 整合包",
    ext: ".mrpack",
    desc: "通用标准，Modrinth / Prism / HMCL / PCL2 通用",
    supportsOnline: true,
  },
  {
    id: "mcbbs",
    title: "MCBBS 整合包",
    ext: ".zip",
    desc: "HMCL / PCL2 国内最常用格式，开箱即装",
    supportsOnline: false,
  },
  {
    id: "multimc",
    title: "MultiMC / Prism",
    ext: ".zip",
    desc: "MultiMC 与 PrismLauncher 实例包",
    supportsOnline: false,
  },
  {
    id: "curseforge",
    title: "CurseForge 整合包",
    ext: ".zip",
    desc: "CurseForge 兼容结构（manifest.json + overrides）",
    supportsOnline: true,
  },
  {
    id: "craftshelf",
    title: "CraftShelf 预设包",
    ext: ".mcpreset.zip",
    desc: "CraftShelf 轻量预设分享包（仅模组 + SHA-256）",
    supportsOnline: false,
  },
];

const LOADER_OPTIONS = [
  { value: "", label: "原版 / 未指定" },
  { value: "fabric", label: "Fabric" },
  { value: "neoforge", label: "NeoForge" },
  { value: "forge", label: "Forge" },
  { value: "quilt", label: "Quilt" },
];

export function ExportModal({ preset, version, onClose }: ExportModalProps) {
  const { t } = useTranslation();
  const pushToast = useAppStore((s) => s.pushToast);
  const setProgress = useAppStore((s) => s.setProgress);

  const isVersionMode = Boolean(version && !preset);
  const initialName = version?.id ?? preset?.name ?? "MyModpack";
  const initialMc = version?.mcVersion ?? preset?.mcVersion ?? "";
  const initialLoaderRaw =
    version?.addons.find((a) =>
      ["fabric", "neoforge", "forge", "quilt"].includes(a.kind.toLowerCase()),
    )?.kind ??
    preset?.loader ??
    "";
  const initialLoader =
    initialLoaderRaw === "mixed" || initialLoaderRaw === "unknown"
      ? ""
      : initialLoaderRaw === "forge-legacy"
        ? "forge"
        : initialLoaderRaw;
  const initialLoaderVer =
    version?.addons.find(
      (a) =>
        a.kind.toLowerCase() === initialLoader &&
        a.version &&
        a.version !== "installed",
    )?.version ?? "";

  const [tab, setTab] = useState<"pack" | "text">("pack");
  const [format, setFormat] = useState<ExportModpackFormat>(
    isVersionMode ? "mrpack" : "craftshelf",
  );
  // Default to "bundled" ("优先使用整合包内置jar" -> offline-ready by default!)
  const [packageMode, setPackageMode] = useState<"bundled" | "online_prefer">("bundled");
  const [packName, setPackName] = useState(initialName);
  const [packVersion, setPackVersion] = useState("1.0.0");
  const [author, setAuthor] = useState("");
  const [description, setDescription] = useState(preset?.description ?? "");
  const [mcVersion, setMcVersion] = useState(initialMc);
  const [loader, setLoader] = useState(initialLoader);
  const [loaderVersion, setLoaderVersion] = useState(initialLoaderVer);
  const [includeDisabled, setIncludeDisabled] = useState(true);
  const [serverSubsetOnly, setServerSubsetOnly] = useState(false);
  const [exportResult, setExportResult] = useState<ExportModpackResult | null>(null);
  const [exporting, setExporting] = useState(false);

  // Version override inspection
  const [versionInspect, setVersionInspect] = useState<VersionExportInspect | null>(null);
  const [loadingInspect, setLoadingInspect] = useState(false);
  const [selectedOverrides, setSelectedOverrides] = useState<string[]>([]);

  // Text export tab (preset mode)
  const [textFormat, setTextFormat] = useState<"markdown" | "text">("markdown");
  const [previewText, setPreviewText] = useState("");
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEscapeKey(onClose, exporting);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (!version) return;
    let cancelled = false;
    setLoadingInspect(true);
    api
      .inspectVersionForExport(version.rootPath, version.id)
      .then((info) => {
        if (cancelled) return;
        setVersionInspect(info);
        if (info.mcVersion) setMcVersion(info.mcVersion);
        if (info.loader) setLoader(info.loader);
        if (info.loaderVersion) setLoaderVersion(info.loaderVersion);
        setSelectedOverrides(
          info.overrideEntries.filter((e) => e.defaultSelected).map((e) => e.relPath),
        );
      })
      .catch((e) => {
        if (!cancelled) pushToast("error", `扫描版本文件失败: ${String(e)}`);
      })
      .finally(() => {
        if (!cancelled) setLoadingInspect(false);
      });
    return () => {
      cancelled = true;
    };
  }, [version, pushToast]);

  useEffect(() => {
    if (tab !== "text" || !preset) return;
    let cancelled = false;
    api
      .exportPresetText(preset.id, textFormat)
      .then((text) => {
        if (!cancelled) setPreviewText(text);
      })
      .catch((e) => {
        if (!cancelled) setPreviewText(`生成失败: ${String(e)}`);
      });
    return () => {
      cancelled = true;
    };
  }, [tab, textFormat, preset]);

  const currentFormatMeta = EXPORT_FORMATS.find((f) => f.id === format) ?? EXPORT_FORMATS[0];

  const toggleOverride = (relPath: string) => {
    setSelectedOverrides((prev) =>
      prev.includes(relPath) ? prev.filter((p) => p !== relPath) : [...prev, relPath],
    );
  };

  const handleExportModpack = async () => {
    const outPath = await api.pickExportModpackPath(packName.trim() || initialName, format);
    if (!outPath) return;
    setExporting(true);
    try {
      const res = await api.exportModpack({
        sourceKind: isVersionMode ? "version" : "preset",
        presetId: preset?.id ?? null,
        rootPath: version?.rootPath ?? null,
        versionId: version?.id ?? null,
        format,
        packageMode: currentFormatMeta.supportsOnline ? packageMode : "bundled",
        outputPath: outPath,
        name: packName.trim() || initialName,
        packVersion: packVersion.trim() || "1.0.0",
        author: author.trim(),
        description: description.trim(),
        mcVersion: mcVersion.trim(),
        loader,
        loaderVersion: loaderVersion.trim() || null,
        includeDisabled,
        includeOverrides: isVersionMode && format !== "craftshelf" ? selectedOverrides : [],
        serverSubsetOnly,
      });
      setProgress(null);
      const excludedMods = res.excludedClientOnlyMods ?? [];
      const parts = [
        res.bundledModCount > 0
          ? t("presets.exportModal.serverResultBundled", {
              count: res.bundledModCount,
            })
          : null,
        res.remoteModCount > 0
          ? t("presets.exportModal.serverResultRemote", {
              count: res.remoteModCount,
            })
          : null,
        res.overrideFileCount > 0
          ? t("presets.exportModal.serverResultOverrides", {
              count: res.overrideFileCount,
            })
          : null,
        excludedMods.length > 0
          ? t("presets.exportModal.filteredClientOnlyToast", {
              count: excludedMods.length,
            })
          : null,
      ].filter(Boolean);
      pushToast(
        "success",
        t("presets.exportModal.exportSuccessToast", {
          format: currentFormatMeta.title,
          summary: parts.join(t("presets.exportModal.listSeparator")),
          size: formatBytes(res.totalBytes),
        }),
      );
      if (serverSubsetOnly) {
        setExportResult(res);
      } else {
        if (res.warnings.length > 0) {
          pushToast("info", res.warnings[0]);
        }
        onClose();
      }
    } catch (e) {
      setProgress(null);
      pushToast("error", `导出失败: ${String(e)}`);
    } finally {
      setExporting(false);
    }
  };

  const handleCopyText = () => {
    navigator.clipboard
      .writeText(previewText)
      .then(() => {
        setCopied(true);
        pushToast("success", "已复制模组清单到剪贴板");
        if (copyTimerRef.current !== null) {
          window.clearTimeout(copyTimerRef.current);
        }
        copyTimerRef.current = window.setTimeout(() => {
          setCopied(false);
          copyTimerRef.current = null;
        }, 1800);
      })
      .catch((e) => {
        pushToast("error", `复制失败: ${String(e)}`);
      });
  };

  const excludedClientOnlyMods = exportResult?.excludedClientOnlyMods ?? [];
  const unknownSideMods = exportResult?.unknownSideMods ?? [];

  const totalMods = isVersionMode ? (versionInspect?.modCount ?? version?.modCount ?? 0) : (preset?.totalMods ?? 0);
  const enabledMods = isVersionMode
    ? (versionInspect?.enabledModCount ?? totalMods)
    : (preset?.enabledMods ?? 0);
  const disabledCount = Math.max(0, totalMods - enabledMods);

  const tabBtnClass = (active: boolean) =>
    `flex items-center justify-center gap-1.5 min-w-0 px-2 py-2 rounded-lg font-medium transition-colors ${
      active
        ? "bg-[var(--bg-surface)] text-[var(--accent-text)] shadow-xs"
        : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
    }`;

  const formatBtnClass = (active: boolean) =>
    `px-2.5 py-1 rounded-lg text-[11px] font-medium border transition-colors ${
      active
        ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)]"
        : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
    }`;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="export-modal-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !exporting) onClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-xl">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <Share2 className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <h2 id="export-modal-title" className="modal-title">
                <span className="truncate">
                  {isVersionMode ? `导出整合包 · ${version?.id}` : `导出与分享 · ${preset?.name}`}
                </span>
              </h2>
              <p className="modal-subtitle">
                {isVersionMode
                  ? "将当前独立版本的模组与配置文件打包为通用或指定启动器整合包"
                  : "导出为通用整合包格式发给任意启动器好友，或复制文本清单"}
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button
              type="button"
              disabled={exporting}
              className="modal-close"
              aria-label="关闭"
              onClick={onClose}
            >
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Tabs (only show Text tab for Preset export) */}
        {!isVersionMode && !exportResult && (
          <div className="shrink-0 px-5 pt-4">
            <div
              role="tablist"
              aria-label="导出方式"
              className="grid grid-cols-2 gap-1 p-1 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs"
            >
              <button
                type="button"
                role="tab"
                aria-selected={tab === "pack"}
                onClick={() => setTab("pack")}
                className={tabBtnClass(tab === "pack")}
              >
                <Package className="w-3.5 h-3.5 shrink-0" />
                <span className="truncate">整合包 / 预设包导出</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={tab === "text"}
                onClick={() => setTab("text")}
                className={tabBtnClass(tab === "text")}
              >
                <FileText className="w-3.5 h-3.5 shrink-0" />
                <span className="truncate">文本 / Markdown 清单</span>
              </button>
            </div>
          </div>
        )}

        {/* Body */}
        <div role="tabpanel" className="modal-body space-y-4">
          {exportResult ? (
            <div className="space-y-3.5">
              <div className="callout callout-success">
                <CheckCircle2 />
                <div className="min-w-0 space-y-0.5">
                  <div className="font-semibold text-xs">
                    {t("presets.exportModal.serverResultTitle")}
                  </div>
                  <div className="text-[11px] opacity-90 tabular-nums">
                    {t("presets.exportModal.serverResultBundled", {
                      count: exportResult.bundledModCount,
                    })}
                    {exportResult.remoteModCount > 0
                      ? ` · ${t("presets.exportModal.serverResultRemote", {
                          count: exportResult.remoteModCount,
                        })}`
                      : ""}
                    {exportResult.overrideFileCount > 0
                      ? ` · ${t("presets.exportModal.serverResultOverrides", {
                          count: exportResult.overrideFileCount,
                        })}`
                      : ""}
                    {` · ${formatBytes(exportResult.totalBytes)}`}
                  </div>
                  <div className="text-[11px] font-mono break-all opacity-80">
                    {exportResult.outputPath}
                  </div>
                </div>
              </div>

              <div className="well p-3 space-y-2">
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                    <Server className="w-3.5 h-3.5 text-emerald-500" />
                    {t("presets.exportModal.excludedClientOnlyTitle")}
                  </span>
                  <span className="text-[11px] font-mono tabular-nums text-[var(--text-secondary)]">
                    {t("presets.exportModal.modCountUnit", {
                      count: excludedClientOnlyMods.length,
                    })}
                  </span>
                </div>
                {excludedClientOnlyMods.length > 0 ? (
                  <ul className="max-h-32 overflow-y-auto space-y-1 text-[11px] font-mono text-[var(--text-secondary)]">
                    {excludedClientOnlyMods.map((name, i) => (
                      <li key={`${name}-${i}`} className="truncate">
                        • {name}
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="text-[11px] text-[var(--text-muted)]">
                    {t("presets.exportModal.excludedClientOnlyEmpty")}
                  </p>
                )}
              </div>

              {unknownSideMods.length > 0 && (
                <div className="well p-3 space-y-2 border-amber-500/35 bg-amber-500/6">
                  <div className="flex items-center justify-between gap-2 text-xs">
                    <span className="font-semibold text-amber-700 dark:text-amber-300 flex items-center gap-1.5">
                      <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                      {t("presets.exportModal.unknownSideTitle")}
                    </span>
                    <span className="text-[11px] font-mono tabular-nums text-amber-700 dark:text-amber-300">
                      {t("presets.exportModal.modCountUnit", {
                        count: unknownSideMods.length,
                      })}
                    </span>
                  </div>
                  <p className="text-[11px] text-[var(--text-secondary)]">
                    {t("presets.exportModal.unknownSideDesc")}
                  </p>
                  <ul className="max-h-32 overflow-y-auto space-y-1 text-[11px] font-mono text-[var(--text-secondary)]">
                    {unknownSideMods.map((name, i) => (
                      <li key={`${name}-${i}`} className="truncate">
                        • {name}
                      </li>
                    ))}
                  </ul>
                </div>
              )}

              {exportResult.warnings.length > 0 && (
                <div className="space-y-1">
                  {exportResult.warnings.map((w, i) => (
                    <p key={i} className="text-[11px] text-[var(--text-muted)] leading-relaxed">
                      • {w}
                    </p>
                  ))}
                </div>
              )}
            </div>
          ) : tab === "pack" ? (
            <>
              {/* Target format cards */}
              <div className="space-y-1.5">
                <div className="field-label">选择目标整合包格式</div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                  {EXPORT_FORMATS.map((item) => {
                    const active = format === item.id;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        onClick={() => setFormat(item.id)}
                        className={`text-left p-2.5 rounded-xl border transition-colors ${
                          active
                            ? "bg-[var(--accent-soft)] border-[var(--accent-border)]"
                            : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                        }`}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span
                            className={`text-xs font-semibold ${
                              active ? "text-[var(--accent-text)]" : "text-[var(--text-primary)]"
                            }`}
                          >
                            {item.title}
                          </span>
                          <code className="text-[10px] font-mono text-[var(--text-muted)]">
                            {item.ext}
                          </code>
                        </div>
                        <p className="mt-0.5 text-[11px] text-[var(--text-secondary)] leading-snug">
                          {item.desc}
                        </p>
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Bundled vs Online Prefer (for mrpack / curseforge) */}
              {currentFormatMeta.supportsOnline && (
                <div className="space-y-1.5">
                  <div className="field-label">模组打包方式</div>
                  <div className="grid grid-cols-2 gap-2">
                    <button
                      type="button"
                      onClick={() => setPackageMode("bundled")}
                      className={`text-left p-2.5 rounded-xl border transition-colors ${
                        packageMode === "bundled"
                          ? "bg-emerald-500/10 border-emerald-500/35"
                          : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                        <HardDrive className="w-3.5 h-3.5 text-emerald-500" />
                        离线直装（内嵌 JAR，默认）
                      </div>
                      <p className="mt-0.5 text-[11px] text-[var(--text-muted)]">
                        全部模组直接打入包内，接收方免联网开箱即玩
                      </p>
                    </button>
                    <button
                      type="button"
                      onClick={() => setPackageMode("online_prefer")}
                      className={`text-left p-2.5 rounded-xl border transition-colors ${
                        packageMode === "online_prefer"
                          ? "bg-sky-500/10 border-sky-500/35"
                          : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                        <Wifi className="w-3.5 h-3.5 text-sky-500" />
                        轻量在线模式
                      </div>
                      <p className="mt-0.5 text-[11px] text-[var(--text-muted)]">
                        反查平台直链缩小体积，未命中模组自动内嵌
                      </p>
                    </button>
                  </div>
                </div>
              )}

              {/* Metadata & Environment */}
              <div className="well p-3 space-y-2.5">
                <div className="grid grid-cols-2 gap-2.5">
                  <div className="field">
                    <label htmlFor="export-pack-name" className="field-label text-[11px]">
                      整合包名称
                    </label>
                    <input
                      id="export-pack-name"
                      value={packName}
                      onChange={(e) => setPackName(e.target.value)}
                      className="input input-sm"
                    />
                  </div>
                  <div className="grid grid-cols-2 gap-2">
                    <div className="field">
                      <label htmlFor="export-pack-ver" className="field-label text-[11px]">
                        包版本
                      </label>
                      <input
                        id="export-pack-ver"
                        value={packVersion}
                        onChange={(e) => setPackVersion(e.target.value)}
                        placeholder="1.0.0"
                        className="input input-sm font-mono"
                      />
                    </div>
                    <div className="field">
                      <label htmlFor="export-pack-author" className="field-label text-[11px]">
                        作者
                      </label>
                      <input
                        id="export-pack-author"
                        value={author}
                        onChange={(e) => setAuthor(e.target.value)}
                        placeholder="可选"
                        className="input input-sm"
                      />
                    </div>
                  </div>
                </div>

                <div className="grid grid-cols-3 gap-2">
                  <div className="field">
                    <label htmlFor="export-mc-ver" className="field-label text-[11px]">
                      Minecraft 版本
                    </label>
                    <input
                      id="export-mc-ver"
                      value={mcVersion}
                      onChange={(e) => setMcVersion(e.target.value)}
                      placeholder="如 1.21.1"
                      className="input input-sm font-mono"
                    />
                  </div>
                  <div className="field">
                    <label htmlFor="export-loader" className="field-label text-[11px]">
                      加载器
                    </label>
                    <select
                      id="export-loader"
                      value={loader}
                      onChange={(e) => setLoader(e.target.value)}
                      className="input input-sm"
                    >
                      {LOADER_OPTIONS.map((o) => (
                        <option key={o.value} value={o.value}>
                          {o.label}
                        </option>
                      ))}
                    </select>
                  </div>
                  <div className="field">
                    <label htmlFor="export-loader-ver" className="field-label text-[11px]">
                      加载器版本
                    </label>
                    <input
                      id="export-loader-ver"
                      value={loaderVersion}
                      onChange={(e) => setLoaderVersion(e.target.value)}
                      placeholder="可选，如 0.16.5"
                      disabled={!loader}
                      className="input input-sm font-mono"
                    />
                  </div>
                </div>

                <div className="field">
                  <label htmlFor="export-pack-desc" className="field-label text-[11px]">
                    整合包简介
                  </label>
                  <input
                    id="export-pack-desc"
                    value={description}
                    onChange={(e) => setDescription(e.target.value)}
                    placeholder="可选，简述整合包玩法或注意事项"
                    className="input input-sm"
                  />
                </div>
              </div>

              {/* Overrides selection (only when exporting an installed version & not craftshelf) */}
              {isVersionMode && format !== "craftshelf" && (
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between text-xs">
                    <span className="font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                      <FolderOpen className="w-3.5 h-3.5 text-[var(--text-muted)]" />
                      勾选要一并打包的配置与资源目录
                    </span>
                    <span className="text-[11px] text-[var(--text-muted)]">
                      已自动排除日志与账号缓存
                    </span>
                  </div>
                  {loadingInspect ? (
                    <div className="well py-4 flex items-center justify-center gap-2 text-xs text-[var(--text-muted)]">
                      <Loader2 className="w-3.5 h-3.5 animate-spin" />
                      正在扫描版本目录...
                    </div>
                  ) : versionInspect && versionInspect.overrideEntries.length > 0 ? (
                    <div className="well max-h-36 overflow-y-auto divide-y divide-[var(--border-subtle)]">
                      {versionInspect.overrideEntries.map((entry) => {
                        const checked = selectedOverrides.includes(entry.relPath);
                        return (
                          <label
                            key={entry.relPath}
                            className="px-3 py-2 flex items-center justify-between gap-2 text-xs hover:bg-[var(--bg-hover)]/50 cursor-pointer"
                          >
                            <div className="flex items-center gap-2 min-w-0">
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={() => toggleOverride(entry.relPath)}
                                className="w-3.5 h-3.5 shrink-0 accent-emerald-500"
                              />
                              <span className="truncate text-[var(--text-primary)]">
                                {entry.label}
                              </span>
                            </div>
                            <span className="text-[11px] text-[var(--text-muted)] tabular-nums shrink-0">
                              {entry.fileCount} 项 · {formatBytes(entry.totalBytes)}
                            </span>
                          </label>
                        );
                      })}
                    </div>
                  ) : (
                    <div className="well py-3 text-center text-[11px] text-[var(--text-muted)]">
                      未检测到额外的配置、光影或材质目录
                    </div>
                  )}
                </div>
              )}

              {/* Server-only mod subset toggle */}
              <label className="well flex items-center justify-between gap-3 px-3 py-2.5 hover:border-[var(--border-strong)] transition-colors cursor-pointer">
                <div className="min-w-0">
                  <div className="text-xs font-medium text-[var(--text-primary)] flex items-center gap-1.5">
                    <Server className="w-3.5 h-3.5 text-emerald-500 shrink-0" />
                    {t("presets.exportModal.serverSubsetLabel")}
                  </div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-muted)]">
                    {t("presets.exportModal.serverSubsetDesc")}
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={serverSubsetOnly}
                  onChange={(e) => setServerSubsetOnly(e.target.checked)}
                  className="w-4 h-4 shrink-0 accent-emerald-500"
                />
              </label>

              {/* Include disabled mods */}
              <label className="well flex items-center justify-between gap-3 px-3 py-2.5 hover:border-[var(--border-strong)] transition-colors cursor-pointer">
                <div className="min-w-0">
                  <div className="text-xs font-medium text-[var(--text-primary)]">
                    同时打包当前已禁用的模组
                  </div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-muted)] tabular-nums">
                    当前共 {totalMods} 个模组（其中 {enabledMods} 个启用，{disabledCount} 个禁用）
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={includeDisabled}
                  onChange={(e) => setIncludeDisabled(e.target.checked)}
                  className="w-4 h-4 shrink-0 accent-emerald-500"
                />
              </label>

              {totalMods === 0 && selectedOverrides.length === 0 && (
                <div className="callout callout-warning">
                  <AlertTriangle />
                  <span>当前没有模组或已勾选的覆盖文件可供打包。</span>
                </div>
              )}
            </>
          ) : (
            <div className="space-y-3">
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-[var(--text-primary)]">清单格式</span>
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    aria-pressed={textFormat === "markdown"}
                    onClick={() => setTextFormat("markdown")}
                    className={formatBtnClass(textFormat === "markdown")}
                  >
                    Markdown 表格
                  </button>
                  <button
                    type="button"
                    aria-pressed={textFormat === "text"}
                    onClick={() => setTextFormat("text")}
                    className={formatBtnClass(textFormat === "text")}
                  >
                    纯文本清单
                  </button>
                </div>
              </div>

              <textarea
                readOnly
                value={previewText}
                rows={12}
                placeholder="正在生成清单..."
                aria-label="模组清单预览"
                className="input p-3 font-mono text-[11px] leading-relaxed"
              />
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="modal-footer">
          {exportResult ? (
            <button type="button" onClick={onClose} className="btn btn-primary">
              <Check />
              {t("common.done")}
            </button>
          ) : (
            <>
              <button type="button" onClick={onClose} disabled={exporting} className="btn btn-ghost">
                关闭
              </button>
              {tab === "pack" ? (
                <button
                  type="button"
                  disabled={exporting || (totalMods === 0 && selectedOverrides.length === 0)}
                  onClick={() => void handleExportModpack()}
                  className="btn btn-primary"
                >
                  {exporting ? <Loader2 className="animate-spin" /> : <Download />}
                  {exporting ? "正在打包整合包..." : `导出 ${currentFormatMeta.ext}`}
                </button>
              ) : (
                <button type="button" onClick={handleCopyText} className="btn btn-primary">
                  {copied ? <Check /> : <Copy />}
                  {copied ? "已复制" : "一键复制"}
                </button>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
