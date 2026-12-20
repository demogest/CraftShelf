import { History, Loader2, Plus, RotateCcw, Trash2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { PresetSnapshot, PresetSummary, SnapshotDiff } from "../../types";

interface Props {
  preset: PresetSummary;
  initialId?: string;
  onClose: () => void;
  onRestored: () => void;
}

const groups = { added: "新增", removed: "移除", changed: "版本或文件变化", toggled: "启用状态" };

export function SnapshotModal({ preset, initialId, onClose, onRestored }: Props) {
  const [list, setList] = useState<PresetSnapshot[]>();
  const [selected, setSelected] = useState(initialId);
  const [diff, setDiff] = useState<SnapshotDiff>();
  const [label, setLabel] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState<"restore" | "delete" | "expire">();
  const [cutoff, setCutoff] = useState("");
  const before = new Date(`${cutoff}T00:00:00`);
  const expired = list?.filter((s) => new Date(s.createdAt) < before).length ?? 0;
  const [error, setError] = useState("");
  const [revision, setRevision] = useState(0);
  const pushToast = useAppStore((s) => s.pushToast);
  const refresh = useAppStore((s) => s.refreshAll);
  const locked = useAppStore((s) => !!s.migrationPendingRestart);
  const inputsDisabled = busy || locked || !!confirm;
  useEscapeKey(() => confirm ? setConfirm(undefined) : onClose(), busy);

  useEffect(() => {
    let active = true;
    api.listPresetSnapshots(preset.id).then((rows) => {
      if (!active) return;
      setList(rows);
      setSelected((id) => rows.some((row) => row.id === id) ? id : rows[0]?.id);
    }).catch((e) => active && setError(String(e)));
    return () => { active = false; };
  }, [preset.id, revision]);

  useEffect(() => {
    if (!selected) return;
    let active = true;
    api.diffPresetSnapshot(preset.id, selected)
      .then((data) => active && setDiff(data))
      .catch((e) => active && setError(String(e)));
    return () => { active = false; };
  }, [preset.id, selected, revision]);

  const select = (id?: string) => {
    setError("");
    setConfirm(undefined);
    if (id !== selected) setDiff(undefined);
    setSelected(id);
  };

  const run = async (action: "create" | "delete" | "restore" | "expire") => {
    setBusy(true);
    setError("");
    try {
      if (action === "create") {
        const id = await api.createPresetSnapshot(preset.id, label.trim() || "手动快照");
        select(id);
        setLabel("");
      } else if (action === "expire") {
        const count = await api.deleteExpiredSnapshots(preset.id, before.toISOString());
        pushToast("success", `已清理 ${count} 个过期快照`);
        select(undefined);
        setCutoff("");
      } else if (selected && action === "delete") {
        await api.deletePresetSnapshot(selected);
        select(undefined);
      } else if (selected) {
        const synced = await api.restorePresetSnapshot(preset.id, selected);
        pushToast("success", synced ? "已恢复快照并同步到游戏目录" : "已恢复预设快照");
        onRestored();
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
      setConfirm(undefined);
      // The preset may already be restored even when syncing the game directory fails.
      setRevision((n) => n + 1);
      if (action === "restore") {
        setDiff(undefined);
        void refresh(preset.id).catch((e) => pushToast("error", `预设列表刷新失败：${String(e)}`));
      }
    }
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="snapshot-title">
      <div className="modal-panel max-w-xl">
        <div className="modal-header">
          <div className="modal-icon"><History /></div>
          <div className="min-w-0 flex-1">
            <h2 className="modal-title truncate" id="snapshot-title">预设快照 · {preset.name}</h2>
            <p className="modal-subtitle">恢复模组、文件名和启用状态。当前生效的预设会同步到已绑定的游戏目录。</p>
          </div>
          <button className="modal-close" disabled={busy} onClick={onClose} aria-label="关闭"><X /></button>
        </div>
        <div className="modal-body space-y-3">
          {locked && <p className="well p-2 text-xs" role="status">数据目录已迁移，快照暂为只读。请重启应用后再创建、恢复或删除快照。</p>}
          <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); if (!inputsDisabled) void run("create"); }}>
            <input className="input flex-1 min-w-0" maxLength={80} aria-label="快照名称" placeholder="快照名称（可选）"
              disabled={inputsDisabled} value={label} onChange={(e) => setLabel(e.target.value)} />
            <button className="btn btn-secondary" disabled={inputsDisabled}><Plus />创建快照</button>
          </form>
          {error && <p className="text-[var(--danger)] break-all" role="alert">{error}</p>}
          {!list && !error && <Loader2 className="animate-spin" />}
          {list?.length === 0 && <p className="empty-state">暂无快照，可先保存当前模组配置。</p>}
          <div className="max-h-48 overflow-auto divide-y divide-[var(--border-subtle)]">
            {list?.map((s) => (
              <button key={s.id} disabled={busy} onClick={() => select(s.id)} aria-pressed={s.id === selected}
                className={`w-full text-left rounded-lg p-2 hover:bg-[var(--bg-hover)] ${s.id === selected ? "bg-[var(--accent-soft)] text-[var(--accent-text)]" : ""}`}>
                <span className="flex justify-between gap-3"><strong className="truncate">{s.label}</strong>
                  <time className="shrink-0 text-xs">{new Date(s.createdAt).toLocaleString()}</time></span>
                <span className="text-xs text-[var(--text-muted)]">
                  {s.reason === "before_update" ? "升级前" : s.reason === "manual" ? "手动" : s.reason}
                  {" · "}{s.modCount} 个模组 · {s.mcVersion || "全部版本"} · {s.loader}
                </span>
              </button>
            ))}
          </div>
          {selected && !diff && !error && <Loader2 className="animate-spin" />}
          {diff && <div className="well p-3 space-y-2 text-xs">
            <strong>恢复后的变化</strong>
            {Object.values(diff).every((values) => !values.length) && <p>与当前预设一致</p>}
            {(Object.keys(groups) as (keyof SnapshotDiff)[]).map((key) => diff[key].length > 0 && (
              <div key={key}><strong>{groups[key]} · {diff[key].length}</strong>
                {diff[key].map((row, i) => <p className="break-all" key={i}>{row}</p>)}
              </div>
            ))}
          </div>}
          {!!list?.length && <details className="text-xs">
            <summary className="cursor-pointer">清理过期快照</summary>
            <div className="flex gap-2 items-center mt-2">
              <input type="date" className="input" aria-label="清理此日期之前的快照" value={cutoff}
                disabled={inputsDisabled} onChange={(e) => setCutoff(e.target.value)} />
              <button className="btn btn-secondary shrink-0" onClick={() => setConfirm("expire")}
                disabled={inputsDisabled || !expired || before.getTime() > Date.now()}>
                清理此前的 {expired} 项
              </button>
            </div>
          </details>}
          {confirm && <p role="alert" className="text-[var(--danger)]">
            {confirm === "expire" ? `确认永久删除此预设在 ${cutoff} 之前的 ${expired} 个快照？` :
              confirm === "restore" ? "恢复将替换预设当前的全部模组配置。确认继续？" : "删除后将无法使用此快照回滚。确认删除？"}
          </p>}
        </div>
        <div className="modal-footer">
          {confirm ? <>
            <button className="btn btn-ghost" disabled={busy} onClick={() => setConfirm(undefined)}>取消</button>
            <button className="btn btn-primary" disabled={busy || locked} onClick={() => void run(confirm)}>
              {busy && <Loader2 className="animate-spin" />}{confirm === "restore" ? "确认恢复" : "确认删除"}
            </button>
          </> : <>
            <button className="btn btn-ghost mr-auto" disabled={!selected || busy || locked} onClick={() => setConfirm("delete")}><Trash2 />删除</button>
            <button className="btn btn-secondary" disabled={busy} onClick={onClose}>返回</button>
            <button className="btn btn-primary" disabled={!selected || !diff || busy || locked} onClick={() => setConfirm("restore")}><RotateCcw />恢复快照</button>
          </>}
        </div>
      </div>
    </div>
  );
}
