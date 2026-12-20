import assert from "node:assert/strict";
import test from "node:test";
import {
  getErrorMessage,
  isAppErrorCode,
  isCancelledError,
  isGameRunningError,
  isRetryableError,
  isUnsupportedPlatformError,
  parseAppError,
} from "../errors.ts";

test("parseAppError reads structured Tauri AppErrorDto objects directly", () => {
  const dto = parseAppError({
    code: "CANCELLED",
    message: "User cancelled download",
    retryable: false,
    params: { taskId: "task-123" },
    details: "aborted at chunk 4",
  });
  assert.equal(dto.code, "CANCELLED");
  assert.equal(dto.message, "User cancelled download");
  assert.equal(dto.retryable, false);
  assert.deepEqual(dto.params, { taskId: "task-123" });
  assert.equal(dto.details, "aborted at chunk 4");
  assert.equal(isCancelledError(dto), true);
  assert.equal(isRetryableError(dto), false);
});

test("parseAppError decodes JSON-serialized AppErrorDto strings and Error messages", () => {
  const raw = JSON.stringify({
    code: "HTTP_ERROR",
    message: "Upstream returned 503",
    params: { status: "503" },
    retryable: true,
  });
  const fromStr = parseAppError(raw);
  assert.equal(fromStr.code, "HTTP_ERROR");
  assert.equal(fromStr.retryable, true);
  assert.deepEqual(fromStr.params, { status: "503" });

  const fromErr = parseAppError(new Error(raw));
  assert.equal(fromErr.code, "HTTP_ERROR");
  assert.equal(isRetryableError(fromErr), true);
});

test("isCancelledError does NOT rely on Chinese substring matching", () => {
  assert.equal(isCancelledError("已取消: something"), false);
  assert.equal(isCancelledError(new Error("用户已取消")), false);
  assert.equal(isCancelledError({ code: "CANCELLED", message: "anything", retryable: false }), true);
  const abort = new Error("Aborted");
  abort.name = "AbortError";
  assert.equal(isCancelledError(abort), true);
});

test("typed helpers detect GAME_RUNNING, UNSUPPORTED_PLATFORM, and format messages cleanly", () => {
  const running = { code: "GAME_RUNNING", message: "Instance is running", retryable: false };
  const unsupported = { code: "UNSUPPORTED_PLATFORM", message: "Windows only", retryable: false };
  assert.equal(isGameRunningError(running), true);
  assert.equal(isUnsupportedPlatformError(unsupported), true);
  assert.equal(isAppErrorCode(running, "GAME_RUNNING"), true);
  assert.equal(getErrorMessage(running), "Instance is running");
  assert.equal(getErrorMessage({ code: "INTERNAL_ERROR", message: "   ", retryable: false }, "fallback"), "fallback");
});
