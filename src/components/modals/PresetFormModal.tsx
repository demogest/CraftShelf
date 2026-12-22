import { FolderOpen, FolderPlus, Loader2, PencilLine, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { getPresetSyncMode, setPresetSyncMode } from "../../api/cas";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { tCas } from "../../i18n/domains/cas";
import { useTranslation } from "../../i18n/useTranslation";
import { useAppStore } from "../../store/useAppStore";
import type { CreatePresetInput, InstalledVersion, PresetSummary } from "../../types";
import type { PresetSyncMode } from "../../types/cas";
import { getErrorMessage } from "../../utils/errors";
import { normalizePathForCompare, PRESET_ACCENT_COLORS } from "../../utils/format";
import { inferDirGroupLabel } from "../../utils/presetGrouping";
import { Tooltip } from "../ui/Tooltip";

export interface PresetFormDefaults {
  targetModsDir?: string | null;
  mcVersion?: string;
  loader?: string;
  name?: string;
}

interface PresetFormModalProps {
  initial?: PresetSummary | null;
  defaults?: PresetFormDefaults | null;
  onClose: () => void;
  onSubmit: (data: CreatePresetInput) => Promise<boolean>;
}

const QUICK_MC_VERSIONS = ["1.21.4", "1.21.1", "1.20.4", "1.20.1", "1.19.2", "1.12.2"];
const LOADERS = [
  { id: "fabric", label: "Fabric" },
  { id: "neoforge", label: "NeoForge" },
  { id: "forge", label: "Forge" },
  { id: "quilt", label: "Quilt" },
  { id: "mixed", label: "混合/通用" },
];

export function getPrimaryLoader(version: InstalledVersion) {
  return version.addons.find(({ kind }) =>
    ["fabric", "neoforge", "forge", "quilt"].includes(kind.toLowerCase()),
  )?.kind.toLowerCase();
}

interface PresetTargetPickerProps {
  versions: InstalledVersion[];
  directory: string | null;
  onChange: (dir: string | null, version?: InstalledVersion) => void;
  disabled: boolean;
  switching?: boolean;
}

export function PresetTargetPicker({
  versions, directory, onChange, disabled, switching = false,
}: PresetTargetPickerProps) {
  const selectRef = useRef<HTMLSelectElement>(null);
  const dirKey = normalizePathForCompare(directory ?? "");
  const match = versions.find((v) => normalizePathForCompare(v.modsDir) === dirKey);
  const value = match?.modsDir ?? directory ?? "";
  const id = switching ? "switch-target-dir" : "preset-target-dir";

  // Shared versions have identical option values. Preserve the user's exact selection.
  useLayoutEffect(() => {
    const select = selectRef.current;
    if (select && select.value !== value) select.value = value;
  }, [value, versions]);

  const browse = async () => {
    try {
      const picked = await api.pickFolder("选择目标游戏 mods 目录");
      if (picked?.trim()) onChange(picked.trim());
    } catch (error) {
      useAppStore.getState().pushToast("error", getErrorMessage(error));
    }
  };

  return (
    <div className="field">
      <label htmlFor={id} className="field-label">
        {switching ? "选择目标游戏版本 / mods 目录" : "绑定游戏版本 / mods 目录"}
      </label>
      <div className="flex items-center gap-2">
        <select
          ref={selectRef}
          id={id}
          disabled={disabled}
          defaultValue={value}
          className="input min-w-0 flex-1 truncate"
          onChange={(e) => {
            const { value, selectedIndex } = e.currentTarget;
            onChange(value || null, versions[selectedIndex - 1]);
          }}
        >
          <option value="">{switching ? "请选择游戏版本" : "暂不绑定（通用模组清单）"}</option>
          {versions.map((v) => (
            <option key={v.id} value={v.modsDir}>
              {v.id}{v.mcVersion ? ` (MC ${v.mcVersion})` : ""}{v.isIsolated ? " · 独立隔离" : ""}
            </option>
          ))}
          {directory && !match && (
            <option value={directory}>自定义目录：{inferDirGroupLabel(directory)}</option>
          )}
        </select>
        <button type="button" disabled={disabled} onClick={browse} className="btn btn-secondary shrink-0">
          <FolderOpen />
          {switching ? "选择自定义 mods 目录" : "浏览目录"}
        </button>
      </div>
      {directory && <p className="field-hint font-mono break-all">{directory}</p>}
      {!switching && <p className="field-hint">不同版本绑定各自目录互不覆盖；多个预设可绑定同一版本互相切换。</p>}
    </div>
  );
}

export function PresetFormModal({ initial, defaults, onClose, onSubmit }: PresetFormModalProps) {
  const { locale } = useTranslation();
  const installedVersions = useAppStore((s) => s.installedVersions);
  const editingId = initial?.id;
  const [syncMode, setSyncMode] = useState<PresetSyncMode | null>(editingId ? null : "hardlink");
  const [modeError, setModeError] = useState("");
  const [name, setName] = useState(initial?.name ?? defaults?.name ?? "");
  const [mcVersion, setMcVersion] = useState(initial?.mcVersion ?? defaults?.mcVersion ?? "1.21.1");
  const [loader, setLoader] = useState(initial?.loader ?? defaults?.loader ?? "fabric");
  const [targetModsDir, setTargetModsDir] = useState<string | null>(
    initial?.targetModsDir ?? defaults?.targetModsDir ?? null,
  );
  const [description, setDescription] = useState(initial?.description ?? "");
  const [accentColor, setAccentColor] = useState(initial?.accentColor ?? PRESET_ACCENT_COLORS[0]);
  const [submitting, setSubmitting] = useState(false);

  useEscapeKey(onClose, submitting);

  useEffect(() => {
    if (!editingId) return;
    let active = true;
    setSyncMode(null);
    setModeError("");
    getPresetSyncMode(editingId)
      .then((mode) => { if (active) setSyncMode(mode); })
      .catch((error) => { if (active) setModeError(getErrorMessage(error)); });
    return () => { active = false; };
  }, [editingId]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || submitting) return;
    setSubmitting(true);
    try {
      const previousPresets = useAppStore.getState().presets;
      const ok = await onSubmit({
        name: name.trim(),
        targetModsDir: targetModsDir?.trim() || null,
        mcVersion: mcVersion.trim(),
        loader,
        description: description.trim(),
        accentColor,
      });
      if (!ok) return;
      // App returns only a boolean. createPreset selects the new ID during refreshAll.
      const store = useAppStore.getState();
      const presetId = editingId ?? store.presets.find((preset) =>
        preset.id === store.selectedPresetId &&
        preset.name === name.trim() &&
        !previousPresets.some((previous) => previous.id === preset.id),
      )?.id;
      if (presetId && syncMode) {
        try {
          await setPresetSyncMode(presetId, syncMode);
          if (store.selectedPresetId === presetId) void store.refreshSyncStatus(presetId);
        } catch (error) {
          store.pushToast("error", tCas(locale, "modeSaveFailed", { error: getErrorMessage(error) }));
        }
      } else if (!presetId && syncMode === "copy") {
        store.pushToast("error", tCas(locale, "modeIdUnknown"));
      }
      // The preset itself was saved. Never submit a second create on mode failure.
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="preset-form-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !submitting) onClose();
      }}
      className="modal-backdrop"
    >
      <form onSubmit={handleSubmit} className="modal-panel">
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">{initial ? <PencilLine /> : <FolderPlus />}</div>
            <div className="min-w-0">
              <h2 id="preset-form-title" className="modal-title">
                <span className="truncate">{initial ? "编辑预设信息" : "新建模组预设"}</span>
              </h2>
              <p className="modal-subtitle">
                {initial
                  ? "修改名称、版本与标识色，不会影响已收录的模组"
                  : "为一套模组组合命名，并指定目标游戏版本与加载器"}
              </p>
            </div>
          </div>
          <Tooltip content="关闭 (Esc)" side="bottom">
            <button type="button" aria-label="关闭" disabled={submitting} onClick={onClose} className="modal-close">
              <X />
            </button>
          </Tooltip>
        </div>

        <div className="modal-body space-y-4">
          <div className="field">
            <label htmlFor="preset-name" className="field-label">
              预设名称 <span className="text-rose-500">*</span>
            </label>
            <input
              id="preset-name"
              type="text"
              required
              autoFocus
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如：1.21.1 原版光影优化 / 科技空岛整合"
              className="input"
            />
          </div>

          <PresetTargetPicker
            versions={installedVersions}
            directory={targetModsDir}
            disabled={submitting}
            onChange={(dir, version) => {
              setTargetModsDir(dir);
              if (initial || !version) return;
              if (version.mcVersion) setMcVersion(version.mcVersion);
              const primaryLoader = getPrimaryLoader(version);
              if (primaryLoader) setLoader(primaryLoader);
            }}
          />

          <div className="field">
            <label htmlFor="preset-mc-version" className="field-label">
              Minecraft 版本
            </label>
            <input
              id="preset-mc-version"
              type="text"
              value={mcVersion}
              onChange={(e) => setMcVersion(e.target.value)}
              placeholder="例如：1.21.1"
              className="input font-mono"
            />
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="field-hint mr-0.5">常用：</span>
              {QUICK_MC_VERSIONS.map((v) => (
                <button
                  key={v}
                  type="button"
                  onClick={() => setMcVersion(v)}
                  aria-pressed={mcVersion === v}
                  className={`h-6 px-2 rounded-md font-mono text-[11px] border transition-colors ${
                    mcVersion === v
                      ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)]"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  {v}
                </button>
              ))}
            </div>
          </div>

          <div className="field">
            <span id="preset-loader-label" className="field-label">
              模组加载器
            </span>
            <div role="group" aria-labelledby="preset-loader-label" className="grid grid-cols-5 gap-1.5">
              {LOADERS.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  onClick={() => setLoader(l.id)}
                  aria-pressed={loader === l.id}
                  className={`h-8 px-1 rounded-xl text-xs font-medium border truncate transition-colors ${
                    loader === l.id
                      ? "bg-[var(--accent)] text-white border-[var(--accent)] shadow-sm"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  {l.label}
                </button>
              ))}
            </div>
          </div>

          <fieldset className="field" disabled={submitting || syncMode === null}>
            <legend className="field-label mb-1.5">{tCas(locale, "mode")}</legend>
            <div className="grid grid-cols-2 gap-1.5">
              {(["hardlink", "copy"] as const).map((mode) => (
                <label
                  key={mode}
                  className={`flex items-center gap-2 rounded-xl border px-2.5 py-2 text-xs font-medium transition-colors has-[:disabled]:opacity-60 has-[:enabled]:cursor-pointer ${
                    syncMode === mode
                      ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent-text)]"
                      : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] text-[var(--text-secondary)] hover:border-[var(--border-strong)]"
                  }`}
                >
                  <input
                    type="radio"
                    name="syncMode"
                    value={mode}
                    checked={syncMode === mode}
                    onChange={() => setSyncMode(mode)}
                    className="shrink-0 accent-[var(--accent)]"
                  />
                  {tCas(locale, mode)}
                </label>
              ))}
            </div>
            {modeError ? (
              <p className="text-[var(--warning)] break-words" role="alert">
                {tCas(locale, "modeLoadFailed", { error: modeError })}
              </p>
            ) : (
              <p className="field-hint">{tCas(locale, syncMode ? "modeHint" : "modeLoading")}</p>
            )}
          </fieldset>

          <div className="field">
            <span id="preset-accent-label" className="field-label">
              标识色
            </span>
            <div
              role="group"
              aria-labelledby="preset-accent-label"
              className="flex flex-wrap items-center gap-2.5 py-0.5"
            >
              {PRESET_ACCENT_COLORS.map((color) => (
                <button
                  key={color}
                  type="button"
                  onClick={() => setAccentColor(color)}
                  aria-label={`标识色 ${color}`}
                  aria-pressed={accentColor === color}
                  className={`w-6 h-6 rounded-full border border-black/10 transition-transform ${
                    accentColor === color
                      ? "scale-110 ring-2 ring-offset-2 ring-offset-[var(--bg-surface)] ring-[var(--accent)]"
                      : "hover:scale-110"
                  }`}
                  style={{ backgroundColor: color }}
                />
              ))}
            </div>
            <span className="field-hint">用于侧边栏与预设头部的色彩标记，便于快速区分。</span>
          </div>

          <div className="field">
            <label htmlFor="preset-description" className="field-label flex items-baseline justify-between">
              预设简介
              <span className="field-hint">选填</span>
            </label>
            <textarea
              id="preset-description"
              rows={3}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder="备注这套预设的用途、光影推荐或服务器地址..."
              className="input"
            />
          </div>
        </div>

        <div className="modal-footer">
          <button type="button" disabled={submitting} onClick={onClose} className="btn btn-ghost">
            取消
          </button>
          <Tooltip content={!name.trim() ? "请先填写预设名称" : null}>
            <span className="inline-flex">
              <button type="submit" disabled={submitting || !name.trim()} className="btn btn-primary">
                {submitting && <Loader2 className="animate-spin" />}
                {submitting ? "保存中..." : initial ? "保存修改" : "创建预设"}
              </button>
            </span>
          </Tooltip>
        </div>
      </form>
    </div>
  );
}
