import { FileArchive, Package, UploadCloud } from "lucide-react";

interface DropOverlayProps {
  visible: boolean;
  targetPresetName: string | null;
}

export function DropOverlay({ visible, targetPresetName }: DropOverlayProps) {
  if (!visible) return null;

  return (
    <div className="fixed inset-0 z-50 bg-[var(--bg-overlay)] backdrop-blur-sm flex items-center justify-center p-6 pointer-events-none animate-backdrop-in">
      <div className="absolute inset-3 rounded-[20px] border-2 border-dashed border-emerald-400/70" aria-hidden="true" />
      <div className="relative max-w-md w-full rounded-2xl border border-emerald-500/40 bg-[var(--bg-surface)] px-8 py-7 text-center shadow-[var(--shadow-xl)] animate-modal-in">
        <div className="w-14 h-14 rounded-2xl bg-emerald-500/15 text-emerald-500 ring-8 ring-emerald-500/5 flex items-center justify-center mx-auto">
          <UploadCloud className="w-7 h-7 motion-safe:animate-bounce" />
        </div>
        <h3 className="mt-4 text-base font-semibold text-[var(--text-primary)]">松开鼠标立即导入</h3>
        <p className="mt-1 text-xs text-[var(--text-muted)]">
          {targetPresetName ? (
            <>
              模组将直接加入预设「
              <span className="font-medium text-[var(--accent-text)]">{targetPresetName}</span>」
            </>
          ) : (
            "模组将存入中央模组库"
          )}
        </p>

        <div className="mt-5 grid grid-cols-2 gap-2 text-left">
          <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2.5 flex items-start gap-2.5">
            <Package className="w-4 h-4 mt-0.5 shrink-0 text-emerald-500" />
            <div className="min-w-0">
              <code className="text-[11px] font-semibold text-[var(--text-primary)]">.jar</code>
              <p className="text-[11px] leading-4 text-[var(--text-muted)]">模组文件，可多选</p>
            </div>
          </div>
          <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 py-2.5 flex items-start gap-2.5">
            <FileArchive className="w-4 h-4 mt-0.5 shrink-0 text-violet-500" />
            <div className="min-w-0">
              <code className="text-[11px] font-semibold text-[var(--text-primary)]">.mrpack / .zip</code>
              <p className="text-[11px] leading-4 text-[var(--text-muted)]">
                Modrinth / CF / HMCL / PCL2 / Prism / 通用整合包
              </p>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
