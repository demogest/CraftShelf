import { create } from "zustand";
import { api } from "../api/tauri.ts";
import type {
  DataDirRecoveryAction,
  DataDirRecoveryState,
  DownloadPolicy,
  FailedDownloadRecord,
  PlatformCapabilities,
  ProgressLogEntry,
  TaskSnapshot,
} from "../types";

export interface TaskState {
  tasks: Record<string, TaskSnapshot>;
  taskOrder: string[];
  taskLogs: Record<string, ProgressLogEntry[]>;
}

function isTerminal({ status }: TaskSnapshot): boolean {
  return status === "completed" || status === "cancelled" || status === "failed";
}

export function sortTasks(tasks: TaskState["tasks"]): string[] {
  return Object.keys(tasks).sort((a, b) => {
    const left = tasks[a];
    const right = tasks[b];
    const group = Number(isTerminal(left)) - Number(isTerminal(right));
    // Rust emits fixed-width RFC 3339 UTC timestamps with nanosecond precision.
    if (group || left.updatedAt === right.updatedAt) return group;
    return left.updatedAt > right.updatedAt ? -1 : 1;
  });
}

export function upsertTask(state: TaskState, task: TaskSnapshot): TaskState {
  const previous = state.tasks[task.taskId];
  if (previous && (previous.updatedAt > task.updatedAt || (isTerminal(previous) && !isTerminal(task)))) {
    return state;
  }
  const tasks = { ...state.tasks, [task.taskId]: task };
  return { ...state, tasks, taskOrder: sortTasks(tasks) };
}

export function removeTask(state: TaskState, taskId: string): TaskState {
  if (!state.tasks[taskId]) return state;
  const tasks = { ...state.tasks };
  const taskLogs = { ...state.taskLogs };
  delete tasks[taskId];
  delete taskLogs[taskId];
  return { ...state, tasks, taskOrder: state.taskOrder.filter((id) => id !== taskId), taskLogs };
}

export function appendTaskLog(
  state: TaskState,
  taskId: string,
  entry: ProgressLogEntry,
  limit = 120,
): TaskState {
  if (!state.tasks[taskId] || limit <= 0) return state;
  const logs = state.taskLogs[taskId] ?? [];
  const next = [...logs, entry].slice(-limit);
  return { ...state, taskLogs: { ...state.taskLogs, [taskId]: next } };
}

export function createProgressLogEntry(
  progress: Pick<TaskSnapshot, "label" | "detail" | "stage">,
  last: ProgressLogEntry | undefined,
  date: Date,
): ProgressLogEntry | null {
  const label = progress.label.trim();
  const message = progress.detail?.trim() || (label.includes("后台处理中 · 已运行") ? "" : label);
  if (!message || message === last?.message) return null;
  const time = [date.getHours(), date.getMinutes(), date.getSeconds()]
    .map((value) => String(value).padStart(2, "0")).join(":");
  return { id: (last?.id ?? 0) + 1, time, message, stage: progress.stage ?? undefined };
}

interface TaskStore extends TaskState {
  showTaskCenter: boolean;
  downloadPolicy: DownloadPolicy | null;
  failedDownloads: FailedDownloadRecord[];
  platformCapabilities: PlatformCapabilities | null;
  dataDirRecovery: DataDirRecoveryState | null;
  initTaskSystem: () => Promise<void>;
  cancelTask: (taskId: string) => Promise<void>;
  pauseTask: (taskId: string) => Promise<void>;
  resumeTask: (taskId: string) => Promise<void>;
  dismissTask: (taskId: string) => Promise<void>;
  clearCompletedTasks: () => Promise<void>;
  retryTaskFailedItem: (taskId: string, itemId: string) => Promise<void>;
  saveDownloadPolicy: (policy: DownloadPolicy) => Promise<void>;
  refreshFailedDownloads: () => Promise<void>;
  retryFailedDownload: (id: string) => Promise<void>;
  clearFailedDownloads: () => Promise<void>;
  resolveDataDirRecovery: (action: DataDirRecoveryAction, newPath?: string | null) => Promise<void>;
  openTaskCenter: () => void;
  closeTaskCenter: () => void;
  toggleTaskCenter: () => void;
}

// Concurrent startup calls share each operation. Only failed steps need a retry.
function once<T>(start: () => Promise<T>) {
  let pending: Promise<T> | undefined;
  return () => (pending ??= start().catch((error) => {
    pending = undefined;
    throw error;
  }));
}

export const useTaskStore = create<TaskStore>((set, get) => {
  let removedDuringLoad: Set<string> | undefined;
  let downloadRequest = 0;

  function remove(taskId: string) {
    removedDuringLoad?.add(taskId);
    set((state) => removeTask(state, taskId));
  }

  function update(task: TaskSnapshot) {
    set((state) => {
      const next = upsertTask(state, task);
      if (next === state) return state;
      const last = state.taskLogs[task.taskId]?.at(-1);
      const entry = createProgressLogEntry(task, last, new Date(task.updatedAt));
      return entry ? appendTaskLog(next, task.taskId, entry) : next;
    });
  }

  const listenUpdates = once(() => api.onTaskUpdated(update));
  const listenRemovals = once(() => api.onTaskRemoved(remove));

  async function loadTasks() {
    removedDuringLoad = new Set();
    try {
      await Promise.all([listenUpdates(), listenRemovals()]);
      const snapshots = await api.listTasks();
      set((state) => {
        const tasks = { ...state.tasks };
        for (const task of snapshots) {
          const current = tasks[task.taskId];
          if (!removedDuringLoad?.has(task.taskId) && (!current || current.updatedAt < task.updatedAt)) {
            tasks[task.taskId] = task;
          }
        }
        return { tasks, taskOrder: sortTasks(tasks) };
      });
    } finally {
      removedDuringLoad = undefined;
    }
  }

  const startup = [
    loadTasks,
    async () => set({ platformCapabilities: await api.getPlatformCapabilities() }),
    async () => set({ dataDirRecovery: await api.getDataDirRecoveryState() }),
    async () => set({ downloadPolicy: await api.getDownloadPolicy() }),
    () => get().refreshFailedDownloads(),
  ].map(once);

  async function initialize() {
    const results = await Promise.allSettled(startup.map((start) => start()));
    const failure = results.find((result) => result.status === "rejected");
    if (failure) throw failure.reason;
  }

  async function control(request: Promise<TaskSnapshot>) {
    const task = await request;
    // A late response must not resurrect a task already dismissed by an event.
    if (get().tasks[task.taskId]) update(task);
  }

  return {
    tasks: {},
    taskOrder: [],
    taskLogs: {},
    showTaskCenter: false,
    downloadPolicy: null,
    failedDownloads: [],
    platformCapabilities: null,
    dataDirRecovery: null,

    initTaskSystem: initialize,
    cancelTask: (id) => control(api.cancelTask(id)),
    pauseTask: (id) => control(api.pauseTask(id)),
    resumeTask: (id) => control(api.resumeTask(id)),
    dismissTask: async (id) => {
      await api.dismissTask(id);
      remove(id);
    },
    clearCompletedTasks: async () => {
      const finished = Object.values(get().tasks).filter(isTerminal);
      await api.clearCompletedTasks();
      for (const task of finished) remove(task.taskId);
    },
    retryTaskFailedItem: (taskId, itemId) => control(api.retryTaskFailedItem(taskId, itemId)),
    saveDownloadPolicy: async (policy) => {
      set({ downloadPolicy: await api.saveDownloadPolicy(policy) });
    },
    refreshFailedDownloads: async () => {
      const request = ++downloadRequest;
      const failedDownloads = await api.listFailedDownloads();
      if (request === downloadRequest) set({ failedDownloads });
    },
    retryFailedDownload: async (id) => {
      try {
        await api.retryFailedDownload(id);
      } finally {
        await get().refreshFailedDownloads();
      }
    },
    clearFailedDownloads: async () => {
      await api.clearFailedDownloads();
      downloadRequest++;
      set({ failedDownloads: [] });
    },
    resolveDataDirRecovery: async (action, newPath) => {
      set({ dataDirRecovery: await api.resolveDataDirRecovery(action, newPath) });
    },
    openTaskCenter: () => set({ showTaskCenter: true }),
    closeTaskCenter: () => set({ showTaskCenter: false }),
    toggleTaskCenter: () => set((state) => ({ showTaskCenter: !state.showTaskCenter })),
  };
});
