export type UpdateCheckStatus = "checking" | "error" | "up_to_date" | "has_updates";

export interface UpdateCheckState<T = unknown> {
  status: UpdateCheckStatus;
  updates: T[];
  error: string | null;
}

const DEFAULT_ERROR_MESSAGE = "检查更新失败，请检查网络连接后重试。";

export function normalizeUpdateCheckError(error: unknown): string {
  if (error === null || error === undefined) {
    return DEFAULT_ERROR_MESSAGE;
  }
  if (error instanceof Error) {
    const msg = error.message.trim();
    return msg || DEFAULT_ERROR_MESSAGE;
  }
  const msg = String(error).trim();
  return msg || DEFAULT_ERROR_MESSAGE;
}

export function createCheckingState<T = unknown>(): UpdateCheckState<T> {
  return {
    status: "checking",
    updates: [],
    error: null,
  };
}

export function resolveUpdateCheckSuccess<T>(updates: readonly T[]): UpdateCheckState<T> {
  const list = [...updates];
  return {
    status: list.length > 0 ? "has_updates" : "up_to_date",
    updates: list,
    error: null,
  };
}

export function resolveUpdateCheckError<T = unknown>(error: unknown): UpdateCheckState<T> {
  return {
    status: "error",
    updates: [],
    error: normalizeUpdateCheckError(error),
  };
}

export function deriveUpdateCheckStatus<T>(
  checking: boolean,
  error: string | null | undefined,
  updates: readonly T[],
): UpdateCheckStatus {
  if (checking) return "checking";
  if (typeof error === "string" && error.trim().length > 0) return "error";
  return updates.length > 0 ? "has_updates" : "up_to_date";
}
