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
import { Tooltip } from "./ui/Tooltip";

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
      <div className="min-h-10 px-4 py-1.5 flex items-center justify-between gap-3 bg-[var(--bg-elevated)]">
        <div className="flex items-center gap-2.5 min-w-0 flex-wrap">
          <button
            type="button"
            onClick={() => setShowConsole(!showConsole)}
            aria-expanded={showConsole}
            className="h-7 -ml-1.5 px-1.5 flex items-center gap-1.5 rounded-lg font-semibold text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
          >
            <Terminal className="w-3.5 h-3.5 text-[var(--accent)]" />
            <span>游戏运行控制台</span>
            {gameLogs.length > 0 && (
              <span className="badge tabular-nums font-medium">{gameLogs.length} 行</span>
            )}
            {showConsole ? (
              <ChevronDown className="w-3.5 h-3.5 text-[var(--text-muted)]" />
            ) : (
              <ChevronUp className="w-3.5 h-3.5 text-[var(--text-muted)]" />
            )}
          </button>

          {runningGames.length > 0 ? (
            runningGames.map((g) => (
              <div
                key={g.instanceId}
                className="h-7 flex items-center gap-1.5 pl-2.5 pr-0.5 rounded-full bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent-text)] max-w-[340px] min-w-0"
              >
                <span
                  className="w-2 h-2 rounded-full bg-[var(--accent)] animate-pulse shrink-0"
                  aria-hidden="true"
                />
                <Tooltip content={`${g.versionId}\n玩家：${g.playerName} · PID ${g.pid}`}>
                  <span className="font-medium truncate min-w-0">
                    {g.versionId}
                    <span className="font-normal opacity-75">
                      {" "}
                      · {g.playerName} · PID {g.pid}
                    </span>
                  </span>
                </Tooltip>
                <Tooltip content="打开游戏运行目录">
                  <button
                    type="button"
                    aria-label="打开游戏运行目录"
                    onClick={() =>
                      void api
                        .openFolderInExplorer(g.gameDir)
                        .catch((e) => pushToast("error", `打开目录失败: ${String(e)}`))
                    }
                    className="btn-icon btn-icon-sm rounded-full text-current hover:bg-[var(--accent-soft-hover)] hover:text-current"
                  >
                    <FolderOpen className="!w-3 !h-3" />
                  </button>
                </Tooltip>
                <Tooltip content="强制终止此游戏进程（未保存的进度可能丢失）">
                  <button
                    type="button"
                    aria-label={`停止 ${g.versionId}`}
                    onClick={() => void stopRunningGame(g.instanceId)}
                    className="h-6 flex items-center gap-1 px-2 rounded-full bg-rose-500/15 hover:bg-rose-500 text-rose-600 dark:text-rose-400 hover:text-white text-[10px] font-semibold transition-colors shrink-0"
                  >
                    <Square className="w-2.5 h-2.5 fill-current" />
                    停止
                  </button>
                </Tooltip>
              </div>
            ))
          ) : (
            <span className="flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
              <span className="w-2 h-2 rounded-full bg-slate-400/70 shrink-0" aria-hidden="true" />
              游戏已退出
            </span>
          )}
        </div>

        <div className="flex items-center gap-1 shrink-0">
          <button
            type="button"
            onClick={handleCopyLogs}
            disabled={gameLogs.length === 0}
            className="btn btn-sm btn-ghost"
          >
            <Copy />
            复制日志
          </button>
          <button
            type="button"
            onClick={() => clearGameLogs()}
            disabled={gameLogs.length === 0}
            className="btn btn-sm btn-ghost"
          >
            <Trash2 />
            清空
          </button>
          {runningGames.length === 0 && (
            <Tooltip content="关闭控制台并清空日志">
              <button
                type="button"
                onClick={() => {
                  clearGameLogs();
                  setShowConsole(false);
                }}
                aria-label="关闭控制台"
                className="btn-icon"
              >
                <X className="!w-3.5 !h-3.5" />
              </button>
            </Tooltip>
          )}
        </div>
      </div>

      {/* Expandable Log Viewport */}
      {showConsole && (
        <div
          ref={logContainerRef}
          onScroll={handleLogScroll}
          role="log"
          aria-label="游戏日志输出"
          className="h-48 max-h-[34vh] overflow-y-auto px-4 py-2.5 bg-[#0c1118] text-slate-200 font-mono text-[11px] leading-relaxed select-text border-t border-black/40"
        >
          {gameLogs.length === 0 ? (
            <div className="h-full flex items-center justify-center gap-2 text-slate-500">
              <Terminal className="w-3.5 h-3.5" />
              等待 Minecraft 输出日志...
            </div>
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
                <div
                  key={entry.seq}
                  className={`whitespace-pre-wrap break-all px-1 -mx-1 rounded-sm hover:bg-white/[0.04] ${colorClass}`}
                >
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
