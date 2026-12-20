import {
  AlertTriangle,
  ChevronDown,
  ChevronUp,
  Copy,
  FileWarning,
  FolderOpen,
  Loader2,
  Square,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/tauri";
import { useAppStore } from "../store/useAppStore";
import { filterLogsByInstance, formatSanitizedLogs } from "../utils/logSanitizer";
import { Tooltip } from "./ui/Tooltip";

export function GameConsoleDrawer() {
  const runningGames = useAppStore((s) => s.runningGames);
  const gameLogs = useAppStore((s) => s.gameLogs);
  const showConsole = useAppStore((s) => s.showConsole);
  const setShowConsole = useAppStore((s) => s.setShowConsole);
  const clearGameLogs = useAppStore((s) => s.clearGameLogs);
  const stopRunningGame = useAppStore((s) => s.stopRunningGame);
  const pushToast = useAppStore((s) => s.pushToast);
  const crashReport = useAppStore((s) => s.crashReport);
  const crashReportInstanceId = useAppStore((s) => s.crashReportInstanceId);
  const crashAnalyzing = useAppStore((s) => s.crashAnalyzing);
  const lastCrashContext = useAppStore((s) => s.lastCrashContext);
  const analyzeCrashForInstance = useAppStore((s) => s.analyzeCrashForInstance);
  const openCrashReportModal = useAppStore((s) => s.openCrashReportModal);
  const dismissLastCrash = useAppStore((s) => s.dismissLastCrash);

  const [selectedInstanceId, setSelectedInstanceId] = useState<string>("all");

  const logContainerRef = useRef<HTMLDivElement | null>(null);
  const logEndRef = useRef<HTMLDivElement | null>(null);
  const isNearBottomRef = useRef(true);

  const instanceOptions = useMemo(() => {
    const map = new Map<
      string,
      { instanceId: string; versionId: string; running: boolean; count: number }
    >();
    for (const g of runningGames) {
      map.set(g.instanceId, {
        instanceId: g.instanceId,
        versionId: g.versionId,
        running: true,
        count: 0,
      });
    }
    for (const entry of gameLogs) {
      const existing = map.get(entry.instanceId);
      if (existing) {
        existing.count += 1;
      } else {
        map.set(entry.instanceId, {
          instanceId: entry.instanceId,
          versionId: entry.versionId,
          running: false,
          count: 1,
        });
      }
    }
    const list = Array.from(map.values());
    const versionCounts = new Map<string, number>();
    for (const item of list) {
      versionCounts.set(item.versionId, (versionCounts.get(item.versionId) ?? 0) + 1);
    }
    return list.map((item) => ({
      ...item,
      label:
        (versionCounts.get(item.versionId) ?? 0) > 1
          ? `${item.versionId} #${item.instanceId.slice(-4)}`
          : item.versionId,
    }));
  }, [runningGames, gameLogs]);

  useEffect(() => {
    if (
      selectedInstanceId !== "all" &&
      !instanceOptions.some((opt) => opt.instanceId === selectedInstanceId)
    ) {
      setSelectedInstanceId("all");
    }
  }, [instanceOptions, selectedInstanceId]);

  const visibleLogs = useMemo(
    () => filterLogsByInstance(gameLogs, selectedInstanceId),
    [gameLogs, selectedInstanceId],
  );

  const lastLogSeq = visibleLogs.length > 0 ? visibleLogs[visibleLogs.length - 1].seq : 0;

  useEffect(() => {
    if (showConsole) {
      isNearBottomRef.current = true;
      logEndRef.current?.scrollIntoView({ behavior: "auto" });
    }
  }, [showConsole, selectedInstanceId]);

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

  if (runningGames.length === 0 && gameLogs.length === 0 && !lastCrashContext) {
    return null;
  }

  const handleCopySanitizedLogs = () => {
    const text = formatSanitizedLogs(visibleLogs);
    navigator.clipboard
      .writeText(text)
      .then(() => {
        pushToast("success", "已脱敏复制日志到剪贴板（已隐藏路径用户名、凭据、UUID 与 IP）");
      })
      .catch((e) => {
        pushToast("error", `复制日志失败: ${String(e)}`);
      });
  };

  const handleDiagnoseClick = () => {
    const targetId =
      selectedInstanceId !== "all"
        ? selectedInstanceId
        : lastCrashContext?.instanceId ??
          instanceOptions[instanceOptions.length - 1]?.instanceId ??
          null;
    if (
      targetId &&
      crashReport &&
      crashReportInstanceId === targetId &&
      lastCrashContext?.instanceId === targetId
    ) {
      openCrashReportModal();
      return;
    }
    void analyzeCrashForInstance({ instanceId: targetId, openModal: true });
  };

  const canDiagnose = Boolean(lastCrashContext || instanceOptions.length > 0);

  return (
    <div className="shrink-0 border-t border-[var(--border-strong)] bg-[var(--bg-surface)] text-xs z-30">
      {/* Crash Alert Banner */}
      {lastCrashContext && (
        <div
          role="alert"
          className="px-4 py-1.5 bg-rose-500/12 border-b border-rose-500/35 flex items-center justify-between gap-2 text-xs text-rose-700 dark:text-rose-300"
        >
          <div className="flex items-center gap-2 min-w-0">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0 text-rose-500" />
            <span className="truncate font-medium">
              游戏异常崩溃（{lastCrashContext.versionId}）
            </span>
          </div>
          <div className="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              disabled={crashAnalyzing}
              onClick={openCrashReportModal}
              className="btn btn-sm bg-rose-500 hover:bg-rose-400 text-white border-transparent font-semibold"
            >
              {crashAnalyzing ? <Loader2 className="animate-spin" /> : <FileWarning />}
              {crashAnalyzing ? "正在诊断..." : "游戏异常崩溃 · 查看诊断报告"}
            </button>
            <button
              type="button"
              aria-label="关闭崩溃提示"
              onClick={dismissLastCrash}
              className="btn-icon btn-icon-sm text-rose-600 dark:text-rose-300"
            >
              <X />
            </button>
          </div>
        </div>
      )}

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
            {visibleLogs.length > 0 && (
              <span className="badge tabular-nums font-medium">
                {selectedInstanceId === "all"
                  ? `${visibleLogs.length} 行`
                  : `${visibleLogs.length} / ${gameLogs.length} 行`}
              </span>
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
          <Tooltip content="分析选中实例或最近崩溃日志并生成脱敏诊断报告">
            <button
              type="button"
              onClick={handleDiagnoseClick}
              disabled={!canDiagnose || crashAnalyzing}
              className="btn btn-sm btn-soft"
            >
              {crashAnalyzing ? <Loader2 className="animate-spin" /> : <FileWarning />}
              智能崩溃诊断
            </button>
          </Tooltip>
          <Tooltip content="复制前自动脱敏本地用户名路径、token、UUID 与 IP">
            <button
              type="button"
              onClick={handleCopySanitizedLogs}
              disabled={visibleLogs.length === 0}
              className="btn btn-sm btn-ghost"
            >
              <Copy />
              脱敏复制日志
            </button>
          </Tooltip>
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
                  dismissLastCrash();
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

      {/* Per-instance filter tabs when multiple running/historical instances exist */}
      {showConsole && instanceOptions.length > 1 && (
        <div className="px-4 py-1.5 border-t border-[var(--border-subtle)] bg-[var(--bg-surface)] flex items-center gap-1.5 overflow-x-auto">
          <span className="text-[10px] text-[var(--text-muted)] shrink-0">实例日志筛选：</span>
          <button
            type="button"
            onClick={() => setSelectedInstanceId("all")}
            className={`h-6 px-2 rounded-full text-[11px] font-medium transition-colors shrink-0 ${
              selectedInstanceId === "all"
                ? "bg-[var(--accent-soft)] text-[var(--accent-text)] border border-[var(--accent-border)]"
                : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] border border-transparent"
            }`}
          >
            全部 ({gameLogs.length})
          </button>
          {instanceOptions.map((opt) => {
            const active = selectedInstanceId === opt.instanceId;
            return (
              <button
                key={opt.instanceId}
                type="button"
                onClick={() => setSelectedInstanceId(opt.instanceId)}
                className={`h-6 px-2 rounded-full text-[11px] font-medium inline-flex items-center gap-1.5 transition-colors shrink-0 ${
                  active
                    ? "bg-[var(--accent-soft)] text-[var(--accent-text)] border border-[var(--accent-border)]"
                    : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] border border-transparent"
                }`}
              >
                <span
                  className={`w-1.5 h-1.5 rounded-full shrink-0 ${
                    opt.running ? "bg-emerald-500 animate-pulse" : "bg-slate-400/70"
                  }`}
                  aria-hidden="true"
                />
                <span>{opt.label}</span>
                <span className="opacity-70 tabular-nums">({opt.count})</span>
              </button>
            );
          })}
        </div>
      )}

      {/* Expandable Log Viewport */}
      {showConsole && (
        <div
          ref={logContainerRef}
          onScroll={handleLogScroll}
          role="log"
          aria-label="游戏日志输出"
          className="h-48 max-h-[34vh] overflow-y-auto px-4 py-2.5 bg-[#0c1118] text-slate-200 font-mono text-[11px] leading-relaxed select-text border-t border-black/40"
        >
          {visibleLogs.length === 0 ? (
            <div className="h-full flex items-center justify-center gap-2 text-slate-500">
              <Terminal className="w-3.5 h-3.5" />
              {gameLogs.length === 0 ? "等待 Minecraft 输出日志..." : "该实例暂无日志输出"}
            </div>
          ) : (
            visibleLogs.map((entry) => {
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
                  {selectedInstanceId === "all" && instanceOptions.length > 1 && (
                    <span className="text-slate-500 mr-1.5">[{entry.versionId}]</span>
                  )}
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
