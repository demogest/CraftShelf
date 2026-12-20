import assert from "node:assert/strict";
import test from "node:test";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import type { TaskSnapshot, TaskStatus } from "../../types/tasks.ts";
import {
  appendTaskLog,
  removeTask,
  sortTasks,
  upsertTask,
  useTaskStore,
  type TaskState,
} from "../../store/useTaskStore.ts";

function task(taskId: string, status: TaskStatus, tick: number): TaskSnapshot {
  return {
    taskId, status, kind: "download", title: "Download", label: taskId,
    current: tick, total: 10, failedItems: [], cancellable: false, pausable: false,
    createdAt: "2026-01-01T00:00:00.000000000Z",
    updatedAt: `2026-01-01T00:00:00.00000000${tick}Z`,
  };
}

const empty: TaskState = { tasks: {}, taskOrder: [], taskLogs: {} };
const log = (id: number) => ({ id, message: `step ${id}`, time: "12:00:00" });

test("sortTasks groups all active states first, preserving nanosecond recency in each group", () => {
  assert.deepEqual(sortTasks({
    a: task("a", "completed", 7), b: task("b", "running", 2),
    c: task("c", "paused", 1), d: task("d", "cancelled", 8),
    e: task("e", "verifying", 5), f: task("f", "failed", 6),
    g: task("g", "committing", 3), h: task("h", "queued", 4),
  }), ["e", "h", "g", "b", "c", "d", "a", "f"]);
});

test("interleaved snapshots of the same kind update only their own ID and reorder on completion", () => {
  const first = upsertTask(empty, task("a", "running", 1));
  const both = upsertTask(first, task("b", "running", 2));
  const next = upsertTask(both, task("a", "verifying", 3));
  const done = upsertTask(next, task("a", "completed", 4));
  assert.deepEqual(first.taskOrder, ["a"]);
  assert.equal(both.tasks.a.current, 1);
  assert.deepEqual(next.taskOrder, ["a", "b"]);
  assert.deepEqual(done.taskOrder, ["b", "a"]);
  assert.equal(done.tasks.b, both.tasks.b);
  assert.equal(done.tasks.a.status, "completed");
});

test("a delayed list or command response cannot rewind progress or reopen a terminal task", () => {
  const state = upsertTask(empty, task("a", "running", 4));
  assert.equal(upsertTask(state, task("a", "queued", 3)), state);
  const done = upsertTask(state, task("a", "failed", 5));
  assert.equal(upsertTask(done, task("a", "running", 5)), done);
  const retried = upsertTask(done, { ...task("a", "failed", 6), label: "retried" });
  assert.equal(retried.tasks.a.label, "retried");
});

test("logs keep the newest entries per task without changing earlier states", () => {
  const both = upsertTask(upsertTask(empty, task("a", "running", 1)), task("b", "running", 2));
  const first = appendTaskLog(both, "b", log(1), 2);
  const next = [1, 2, 3].reduce((s, id) => appendTaskLog(s, "a", log(id), 2), first);
  assert.deepEqual(next.taskLogs.a, [log(2), log(3)]);
  assert.deepEqual(next.taskLogs.b, [log(1)]);
  assert.deepEqual(first.taskLogs, { b: [log(1)] });
});

test("removing one task also removes its logs and ignores late log events", () => {
  const both = upsertTask(upsertTask(empty, task("a", "completed", 1)), task("b", "running", 2));
  const before = appendTaskLog(appendTaskLog(both, "a", log(1)), "b", log(2));
  const after = removeTask(before, "a");
  assert.deepEqual(after, { tasks: { b: both.tasks.b }, taskOrder: ["b"], taskLogs: { b: [log(2)] } });
  assert.deepEqual(before.taskLogs.a, [log(1)]);
  assert.equal(removeTask(after, "a"), after);
  assert.equal(appendTaskLog(after, "a", log(3)), after);
});

test("startup merges live events with a delayed list and commands preserve concurrent changes", async (t) => {
  globalThis.window = { crypto: globalThis.crypto } as Window & typeof globalThis;
  t.after(() => {
    clearMocks();
    Reflect.deleteProperty(globalThis, "window");
    useTaskStore.setState(useTaskStore.getInitialState(), true);
  });
  const policy = {
    maxConcurrency: 4, speedLimitKbps: null, proxyMode: "system" as const,
    customProxyUrl: null, enableResume: true, maxRetries: 2,
  };
  const platform = {
    os: "windows", arch: "x86_64", supportTier: "stable", credentialBackend: "keyring",
    appUpdaterSupported: true, javaAutoInstallSupported: true,
    protocolHandlerSupported: true, mrpackAssociationSupported: true,
  };
  let lists = 0;
  let firstPolicyRead = true;
  mockIPC(async (command, args) => {
    switch (command) {
      case "list_tasks":
        lists++;
        await emit("task-updated", task("a", "running", 3));
        await emit("task-removed", "b");
        return [task("a", "queued", 1), task("b", "completed", 2), task("c", "failed", 1)];
      case "get_platform_capabilities": return platform;
      case "get_data_dir_recovery_state": return null;
      case "get_download_policy":
        if (firstPolicyRead) {
          firstPolicyRead = false;
          throw new Error("policy unavailable");
        }
        return policy;
      case "list_failed_downloads": return [];
      case "pause_task":
        assert.deepEqual(args, { taskId: "a" });
        return task("a", "paused", 4);
      case "clear_completed_tasks":
        await emit("task-updated", task("a", "completed", 5));
        return 1;
      case "save_download_policy":
        assert.deepEqual(args, { policy: { ...policy, speedLimitKbps: 0 } });
        return policy;
      default: throw new Error(command);
    }
  }, { shouldMockEvents: true });

  const state = useTaskStore.getState;
  await assert.rejects(
    Promise.all([state().initTaskSystem(), state().initTaskSystem()]),
    /policy unavailable/,
  );
  assert.equal(lists, 1);
  assert.deepEqual(state().taskOrder, ["a", "c"]);
  assert.equal(state().tasks.a.current, 3);
  assert.equal(state().taskLogs.a.length, 1);
  assert.deepEqual(state().platformCapabilities, platform);
  assert.equal(state().downloadPolicy, null);
  await state().initTaskSystem();
  assert.equal(lists, 1);
  assert.deepEqual(state().downloadPolicy, policy);
  await state().pauseTask("a");
  assert.equal(state().tasks.a.status, "paused");
  await state().clearCompletedTasks();
  assert.deepEqual(state().taskOrder, ["a"]);
  await emit("task-removed", "a");
  assert.deepEqual(state().taskLogs, {});
  await state().saveDownloadPolicy({ ...policy, speedLimitKbps: 0 });
  assert.equal(state().downloadPolicy?.speedLimitKbps, null);
});
