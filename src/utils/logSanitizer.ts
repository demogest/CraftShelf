const MAX_SANITIZED_LINE_LENGTH = 8192;

const CREDENTIAL_MARKERS = [
  "accesstoken",
  "access_token",
  "access-token",
  "access token",
  "clienttoken",
  "client_token",
  "client-token",
  "client token",
  "refreshtoken",
  "refresh_token",
  "refresh-token",
  "refresh token",
  "idtoken",
  "id_token",
  "id-token",
  "id token",
  "sessiontoken",
  "session_token",
  "session-token",
  "session token",
  "authtoken",
  "auth_token",
  "auth-token",
  "auth token",
  "xbl_token",
  "xsts_token",
  "mc_token",
  "user_token",
  "--token ",
  "--token=",
  "token=",
  "token =",
  "token:",
  "\"token\"",
  "clientsecret",
  "client_secret",
  "client-secret",
  "client secret",
  "bearer ",
  "bearer\t",
  "bearer:",
  "bearer=",
  "session=",
  "session:",
  "sessionid",
  "session id",
  "session_id",
  "session-id",
  "--session",
  "api-key",
  "apikey",
  "api_key",
  "api key",
  "x-api-key",
  "x_api_key",
  "authorization:",
  "authorization=",
  "cookie:",
  "set-cookie:",
  "cookie=",
  "\"password\"",
  "'password'",
  "--password ",
  "--password=",
  "password=",
  "password =",
  "password:",
  "\"passwd\"",
  "'passwd'",
  "--passwd ",
  "--passwd=",
  "passwd=",
  "passwd:",
  "\"passphrase\"",
  "'passphrase'",
  "--passphrase ",
  "--passphrase=",
  "passphrase=",
  "passphrase:",
  "\"pwd\"",
  "'pwd'",
  "--pwd ",
  "--pwd=",
  "pwd=",
  "pwd:",
  "'token'",
  "$2a$",
  "$2b$",
  "$2y$",
];

const CREDENTIAL_PATTERN_RE =
  /(?:--?(?:password|passwd|passphrase|token|pwd)\s+|(?:password|passwd|passphrase)['"]?\s*[:=]|\b(?:pwd|token|apitoken|authtoken|csrftoken|bearertoken|jwttoken|authorization|cookie|set-cookie|api[-_ ]?key|client[-_ ]?secret)['"]?\s*[:=])/i;

const HOME_PATH_RE = /(?:\\\\users\\\\|\\users\\|\/users\/|\/home\/)[\\/]*[^\\/"\t\r\n]*/gi;
const JWT_RE = /\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b/g;
const DASHED_UUID_RE =
  /(?<![0-9a-fA-F])[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}(?![0-9a-fA-F])/g;
const COMPACT_UUID_RE = /(?<![0-9a-fA-F])[0-9a-fA-F]{32}(?![0-9a-fA-F])/g;
const IPV4_PART = String.raw`(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)`;
const IPV4_RE = new RegExp(
  String.raw`(?<![0-9.])(?:${IPV4_PART}\.){3}${IPV4_PART}(?![0-9.])`,
  "g",
);
const IPV6_MAPPED_RE = new RegExp(
  String.raw`(?<![0-9a-zA-Z_:])(?:(?:[0-9a-fA-F]{1,4}:){1,5}|::)(?:[fF]{4}:)?(?:${IPV4_PART}\.){3}${IPV4_PART}(?:%[0-9a-zA-Z_.-]+)?(?![0-9a-zA-Z_.:])`,
  "g",
);
const IPV6_RE =
  /(?<![0-9a-zA-Z_:])(?:(?:[0-9a-fA-F]{1,4}:){7}[0-9a-fA-F]{1,4}|(?:[0-9a-fA-F]{1,4}:){2,7}:|::(?:[0-9a-fA-F]{1,4}:){0,6}[0-9a-fA-F]{1,4}|(?:[0-9a-fA-F]{1,4}:){1,6}:[0-9a-fA-F]{1,4}|(?:[0-9a-fA-F]{1,4}:){1,5}(?::[0-9a-fA-F]{1,4}){1,2}|(?:[0-9a-fA-F]{1,4}:){1,4}(?::[0-9a-fA-F]{1,4}){1,3}|(?:[0-9a-fA-F]{1,4}:){1,3}(?::[0-9a-fA-F]{1,4}){1,4}|(?:[0-9a-fA-F]{1,4}:){1,2}(?::[0-9a-fA-F]{1,4}){1,5}|[0-9a-fA-F]{1,4}:(?::[0-9a-fA-F]{1,4}){1,6})(?:%[0-9a-zA-Z_.-]+)?(?![0-9a-zA-Z_:])/g;

function findEarliestCredentialMarker(lowerLine: string): number {
  let earliest = -1;
  for (const marker of CREDENTIAL_MARKERS) {
    const idx = lowerLine.indexOf(marker);
    if (idx !== -1 && (earliest === -1 || idx < earliest)) {
      earliest = idx;
    }
  }
  const match = CREDENTIAL_PATTERN_RE.exec(lowerLine);
  if (match && (earliest === -1 || match.index < earliest)) {
    earliest = match.index;
  }
  return earliest;
}

/**
 * Redacts credentials, tokens, local home directory usernames, UUIDs, and IP addresses
 * from a single log line. Idempotent: calling twice yields the same output.
 */
export function sanitizeLogLine(line: string): string {
  if (line.length > MAX_SANITIZED_LINE_LENGTH) {
    return "[已省略过长日志行]";
  }
  const lower = line.toLowerCase();
  const markerIdx = findEarliestCredentialMarker(lower);
  const head = markerIdx === -1 ? line : line.slice(0, markerIdx);

  let clean = head
    .replace(HOME_PATH_RE, "[用户目录]")
    .replace(JWT_RE, "[凭据已隐藏]")
    .replace(DASHED_UUID_RE, "[UUID]")
    .replace(COMPACT_UUID_RE, "[UUID]")
    .replace(IPV6_MAPPED_RE, "[IP]")
    .replace(IPV4_RE, "[IP]")
    .replace(IPV6_RE, "[IP]");

  if (markerIdx !== -1) {
    clean += "[凭据已隐藏]";
  }

  return clean.length > MAX_SANITIZED_LINE_LENGTH
    ? clean.slice(0, MAX_SANITIZED_LINE_LENGTH)
    : clean;
}

/**
 * Sanitizes multi-line game log text line by line.
 */
export function sanitizeLogText(raw: string): string {
  if (!raw) return "";
  return raw.split(/\r?\n/).map(sanitizeLogLine).join("\n");
}

export interface LogLineLike {
  instanceId: string;
  versionId: string;
  line: string;
}

/**
 * Filters log entries to a specific instanceId, or returns all entries when selectedInstanceId is "all".
 */
export function filterLogsByInstance<T extends LogLineLike>(
  entries: readonly T[],
  selectedInstanceId: string,
): T[] {
  if (!selectedInstanceId || selectedInstanceId === "all") {
    return entries.slice();
  }
  return entries.filter((entry) => entry.instanceId === selectedInstanceId);
}

/**
 * Formats and sanitizes log entries for clipboard sharing.
 */
export function formatSanitizedLogs(
  entries: ReadonlyArray<{ versionId: string; line: string }>,
): string {
  return entries
    .map((entry) => `[${sanitizeLogLine(entry.versionId)}] ${sanitizeLogLine(entry.line)}`)
    .join("\n");
}
