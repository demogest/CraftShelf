export type AppErrorCode =
  | "IO_ERROR"
  | "DB_ERROR"
  | "ZIP_ERROR"
  | "JSON_ERROR"
  | "INVALID_INPUT"
  | "NOT_FOUND"
  | "CANCELLED"
  | "CONFLICT"
  | "GAME_RUNNING"
  | "UNSUPPORTED_PLATFORM"
  | "NETWORK_TIMEOUT"
  | "HTTP_ERROR"
  | "HASH_MISMATCH"
  | "PROXY_ERROR"
  | "DATA_DIR_UNAVAILABLE"
  | "INTERNAL_ERROR"
  | (string & {});

export interface AppErrorDto {
  code: AppErrorCode;
  message: string;
  params?: Record<string, string>;
  retryable: boolean;
  details?: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function parseDtoObject(value: unknown): AppErrorDto | null {
  if (!isRecord(value)) return null;
  if (typeof value.code !== "string" || typeof value.message !== "string") {
    return null;
  }
  const params: Record<string, string> = {};
  if (isRecord(value.params)) {
    for (const [k, v] of Object.entries(value.params)) {
      if (typeof v === "string") {
        params[k] = v;
      } else if (v !== null && v !== undefined) {
        params[k] = String(v);
      }
    }
  }
  return {
    code: value.code,
    message: value.message,
    params: Object.keys(params).length > 0 ? params : undefined,
    retryable: Boolean(value.retryable),
    details: typeof value.details === "string" && value.details.length > 0 ? value.details : undefined,
  };
}

function tryParseJsonDto(raw: string): AppErrorDto | null {
  const trimmed = raw.trim();
  if (!trimmed.startsWith("{") || !trimmed.endsWith("}")) return null;
  try {
    return parseDtoObject(JSON.parse(trimmed));
  } catch {
    return null;
  }
}

export function parseAppError(err: unknown): AppErrorDto {
  const direct = parseDtoObject(err);
  if (direct) return direct;

  if (err instanceof Error) {
    if (err.name === "AbortError") {
      return {
        code: "CANCELLED",
        message: err.message || "Operation cancelled",
        retryable: false,
      };
    }
    const fromJson = tryParseJsonDto(err.message);
    if (fromJson) return fromJson;
    return {
      code: "INTERNAL_ERROR",
      message: err.message || "Unknown error",
      retryable: false,
    };
  }

  if (typeof err === "string") {
    const fromJson = tryParseJsonDto(err);
    if (fromJson) return fromJson;
    return {
      code: "INTERNAL_ERROR",
      message: err,
      retryable: false,
    };
  }

  if (isRecord(err) && typeof err.message === "string") {
    const fromJson = tryParseJsonDto(err.message);
    if (fromJson) return fromJson;
    return {
      code: typeof err.code === "string" ? err.code : "INTERNAL_ERROR",
      message: err.message,
      retryable: Boolean(err.retryable),
      details: typeof err.details === "string" ? err.details : undefined,
    };
  }

  return {
    code: "INTERNAL_ERROR",
    message: err === null || err === undefined ? "Unknown error" : String(err),
    retryable: false,
  };
}

export function isAppErrorCode(err: unknown, code: AppErrorCode): boolean {
  return parseAppError(err).code === code;
}

export function isCancelledError(err: unknown): boolean {
  return isAppErrorCode(err, "CANCELLED");
}

export function isGameRunningError(err: unknown): boolean {
  return isAppErrorCode(err, "GAME_RUNNING");
}

export function isUnsupportedPlatformError(err: unknown): boolean {
  return isAppErrorCode(err, "UNSUPPORTED_PLATFORM");
}

export function isRetryableError(err: unknown): boolean {
  return parseAppError(err).retryable;
}

export function getErrorMessage(err: unknown, fallback = "Unknown error"): string {
  const parsed = parseAppError(err);
  const msg = parsed.message.trim();
  return msg.length > 0 ? msg : fallback;
}
