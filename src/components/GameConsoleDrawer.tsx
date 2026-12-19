import {
  ChevronDown,
  ChevronUp,
  Copy,
  FolderOpen,
  Square,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { useEffect, useRef } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";

export function GameConsoleDrawer() {
  const runningGames = useAppStore((s) => s.runningGames);
  const gameLogs = useAppStore((s) => s.gameLogs);
  const showConsole = useAppStore((s) => s.showConsole);
  const setShowConsole = useAppStore((s) => s.setShowConsole);
  const clearGameLogs = useAppStore((s) => s.clearGameLogs);
  const stopRunningGame = useAppStore((s) => s.stopRunningGame);
  const pushToast = useAppStore((s) => s.pushToast);

  const logContainerRef = useRef<HTMLDivElement | null>(null);
  const logEndRef = useRef<HTMLDivElement | null>(null);
  const isNearBottomRef = useRef(true);

  const lastLogSeq = gameLogs.length > 0 ? gameLogs[gameLogs.length - 1].seq : 0;

  useEffect(() => {
    if (showConsole) {
      isNearBottomRef.current = true;
      logEndRef.current?.scrollIntoView({ behavior: "auto" });
    }
  }, [showConsole]);

  useEffect(() => {
    if (showConsole && isNearBottomRef.current) {
      logEndRef.current?.scrollIntoView({ behavior: "auto" });
    }
  }, [lastLogSeq, showConsole]);

  const handleLogScroll = () => {
    const el = logContainerRef.current;
    if (!el) return;
    isNearBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
  };

  if (runningGames.length === 0 && gameLogs.length === 0) {
    return null;
  }

  const handleCopyLogs = () => {
    const text = gameLogs.map((l) => `[${l.versionId}] ${l.line}`).join("\n");
    navigator.clipboard
      .writeText(text)
      .then(() => {
        pushToast("success", "已复制游戏日志到剪贴板");
      })
      .catch((e) => {
        pushToast("error", `复制日志失败: ${String(e)}`);
      });
  };

  return (
    <div className="shrink-0 border-t border-[var(--border-strong)] bg-[var(--bg-surface)] text-xs z-30">
      {/* Compact Status Bar */}
      <div className="px-4 py-2 flex items-center justify-between gap-3 bg-[var(--bg-elevated)]">
        <div className="flex items-center gap-2.5 min-w-0 flex-wrap">
          <button
            type="button"
            onClick={() => setShowConsole(!showConsole)}
            className="flex items-center gap-1.5 font-semibold text-[var(--text-primary)] hover:text-emerald-500 transition-colors"
          >
            <Terminal className="w-3.5 h-3.5 text-emerald-500" />
            <span>游戏运行控制台</span>
            {showConsole ? (
              <ChevronDown className="w-3.5 h-3.5 opacity-70" />
            ) : (
              <ChevronUp className="w-3.5 h-3.5 opacity-70" />
            )}
          </button>

          {runningGames.length > 0 ? (
            runningGames.map((g) => (
              <div
                key={g.instanceId}
                className="flex items-center gap-1.5 px-2.5 py-0.5 rounded-full bg-emerald-500/15 border border-emerald-500/35 text-emerald-700 dark:text-emerald-300 max-w-[320px]"
              >
                <span className="w-2 h-2 rounded-full bg-emerald-500 animate-pulse shrink-0" />
                <span className="font-medium truncate">
                  {g.versionId} ({g.playerName} · PID {g.pid})
                </span>
                <button
                  type="button"
                  title="打开游戏运行目录"
                  aria-label="打开游戏运行目录"
                  onClick={() =>
                    void api
                      .openFolderInExplorer(g.gameDir)
                      .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
                  }
                  className="p-0.5 rounded hover:bg-emerald-500/20 shrink-0"
                >
                  <FolderOpen className="w-3 h-3" />
                </button>
                <button
                  type="button"
                  title="强制终止此游戏进程"
                  onClick={() => void stopRunningGame(g.instanceId)}
                  className="flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-rose-500/20 hover:bg-rose-500 text-rose-600 dark:text-rose-400 hover:text-white text-[10px] font-semibold transition-colors shrink-0"
                >
                  <Square className="w-2.5 h-2.5 fill-current" />
                  停止
                </button>
              </div>
            ))
          ) : (
            <span className="text-[11px] text-[var(--text-muted)]">
              游戏已退出 · 共记录 {gameLogs.length} 行日志
            </span>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            onClick={handleCopyLogs}
            className="flex items-center gap-1 px-2 py-1 rounded-lg bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] text-[11px]"
          >
            <Copy className="w-3 h-3" />
            复制日志
          </button>
          <button
            type="button"
            onClick={() => clearGameLogs()}
            className="flex items-center gap-1 px-2 py-1 rounded-lg bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] text-[11px]"
          >
            <Trash2 className="w-3 h-3" />
            清空
          </button>
          {runningGames.length === 0 && (
            <button
              type="button"
              onClick={() => {
                clearGameLogs();
                setShowConsole(false);
              }}
              className="p-1 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              title="关闭控制台"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          )}
        </div>
      </div>

      {/* Expandable Log Viewport */}
      {showConsole && (
        <div
          ref={logContainerRef}
          onScroll={handleLogScroll}
          className="h-48 max-h-[34vh] overflow-y-auto px-4 py-2.5 bg-[#0c1118] text-slate-200 font-mono text-[11px] leading-relaxed select-text"
        >
          {gameLogs.length === 0 ? (
            <div className="text-slate-500">等待 Minecraft 输出日志...</div>
          ) : (
            gameLogs.map((entry) => {
              const colorClass =
                entry.stream === "system"
                  ? "text-emerald-400"
                  : entry.stream === "stderr" ||
                      entry.line.includes("ERROR") ||
                      entry.line.includes("Exception")
                    ? "text-rose-400"
                    : entry.line.includes("WARN")
                      ? "text-amber-300"
                      : "text-slate-200";
              return (
                <div key={entry.seq} className={`whitespace-pre-wrap break-all ${colorClass}`}>
                  {entry.line}
                </div>
              );
            })
          )}
          <div ref={logEndRef} />
        </div>
      )}
    </div>
  );
}
