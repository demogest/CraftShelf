import { UploadCloud } from "lucide-react";

interface DropOverlayProps {
  visible: boolean;
  targetPresetName: string | null;
}

export function DropOverlay({ visible, targetPresetName }: DropOverlayProps) {
  if (!visible) return null;

  return (
    <div className="fixed inset-0 z-50 bg-black/55 backdrop-blur-sm flex items-center justify-center p-6 pointer-events-none animate-fade-in">
      <div className="max-w-md w-full rounded-3xl border-2 border-dashed border-emerald-400 bg-[var(--bg-surface)]/95 p-8 text-center shadow-2xl space-y-3">
        <div className="w-16 h-16 rounded-2xl bg-emerald-500/15 text-emerald-400 flex items-center justify-center mx-auto">
          <UploadCloud className="w-8 h-8" />
        </div>
        <h3 className="text-base font-bold text-[var(--text-primary)]">松开鼠标立即导入</h3>
        <p className="text-xs text-[var(--text-secondary)] leading-relaxed">
          支持拖入多个 <code>.jar</code> 模组文件
          {targetPresetName ? `（将直接加入「${targetPresetName}」）` : "（将存入中央模组库）"}，
          <br />
          或拖入 <code>.mcpreset.zip</code> 完整预设分享包进行导入。
        </p>
      </div>
    </div>
  );
}
