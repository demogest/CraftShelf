import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  filterLogsByInstance,
  formatSanitizedLogs,
  sanitizeLogLine,
  sanitizeLogText,
} from "../logSanitizer.ts";

describe("sanitizeLogLine", () => {
  it("masks local user home directories on Windows and POSIX including spaces and apostrophes", () => {
    const cases = [
      String.raw`C:\Users\Alice\AppData\Roaming\.minecraft\mods`,
      String.raw`D:\\Users\\Alice Smith\\mods\sodium.jar`,
      String.raw`C:\Users\Alice'Smith\mods`,
      "C:/Users/Bob/Desktop/instance",
      "/Users/Charlie/Library/Application Support/minecraft",
      "/home/dave/.minecraft/logs/latest.log",
    ];
    for (const input of cases) {
      const cleaned = sanitizeLogLine(input);
      assert.match(cleaned, /\[用户目录\]/, input);
      assert.doesNotMatch(cleaned, /Alice|Bob|Charlie|dave/i, input);
      assert.equal(sanitizeLogLine(cleaned), cleaned, `not idempotent: ${cleaned}`);
    }
  });

  it("masks tokens, bearer headers, session ids, api keys, passwords, and JWTs", () => {
    const secrets = [
      `{"access_token": "super-secret-value"}`,
      "Authorization: Bearer abc.def.ghi-secret",
      "Launching with --accessToken secret123 --uuid 1234",
      "Session ID: secret-session-token",
      "client_token=secret-client",
      "refreshToken: secret-refresh",
      "x-api-key: secret-key-999",
      "password=secret-pass",
      "token payload eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c done",
      "hash $2b$10$secretbcryptvalue",
      "id_token=secret-id-token",
      "client_secret=secret-client-secret",
      `{"token":"secret-json-token"}`,
      "--token secret-cli-token",
      "session_token=secret-session-token",
      "auth_token: secret-auth-token",
      "xbl_token=secret-xbl",
      "xsts_token=secret-xsts",
      "cookie: session_cookie=secret-cookie",
      "pwd=secret-pwd",
      "passphrase: secret-phrase",
      "https://example.com/cb?token=secret-query-token",
      `{"password":"secret-json-password"}`,
      `{"password" : "secret-json-password-spaced"}`,
      "password = secret-eq-spaced",
      "password   =   secret-eq-multi-spaced",
      "--password secret-cli-password",
      "--password=secret-cli-eq-password",
      "token: secret-colon-token",
      "token : secret-colon-spaced-token",
      "token = secret-eq-spaced-token",
      "sessionToken: secret-session-token",
      "sessionToken=secret-session-token",
      "--passwd secret-passwd",
      "{'password': 'secret-single-quoted-password'}",
      "{'token': 'secret-single-quoted-token'}",
      "db_password=secret-db-password",
      "-Djavax.net.ssl.trustStorePassword=secret-truststore",
      "apiToken: secret-api-token",
      "csrfToken = secret-csrf-token",
      "authorization : Basic secret-basic-auth",
      "cookie = sid=secret-cookie-value",
    ];
    for (const line of secrets) {
      const cleaned = sanitizeLogLine(line);
      assert.match(cleaned, /\[凭据已隐藏\]/, line);
      assert.doesNotMatch(cleaned, /secret|SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV/i, line);
      assert.equal(sanitizeLogLine(cleaned), cleaned, `not idempotent: ${cleaned}`);
    }
    assert.equal(
      sanitizeLogLine("Loaded 12 tokens successfully; Tokenizer initialized"),
      "Loaded 12 tokens successfully; Tokenizer initialized",
    );
    assert.equal(
      sanitizeLogLine("passwordless login enabled"),
      "passwordless login enabled",
    );
  });

  it("masks dashed and compact UUIDs without corrupting longer hex hashes", () => {
    const dashed = "Player uuid=550e8400-e29b-41d4-a716-446655440000 joined";
    const compact = "id:0123456789abcdef0123456789abcdef";
    const sha256 = "sha256=" + "a".repeat(64);
    assert.equal(sanitizeLogLine(dashed), "Player uuid=[UUID] joined");
    assert.equal(sanitizeLogLine(compact), "id:[UUID]");
    assert.equal(sanitizeLogLine(sha256), sha256);
    assert.equal(sanitizeLogLine(sanitizeLogLine(dashed)), sanitizeLogLine(dashed));
  });

  it("masks IPv4 and IPv6 addresses while leaving Minecraft versions, timestamps, and Java method refs intact", () => {
    assert.equal(sanitizeLogLine("Connecting to 192.168.1.42:25565"), "Connecting to [IP]:25565");
    assert.equal(sanitizeLogLine("Connecting to 2001:db8::1"), "Connecting to [IP]");
    assert.equal(sanitizeLogLine("Connecting to ::1"), "Connecting to [IP]");
    assert.equal(sanitizeLogLine("Connecting to [::1]:25565"), "Connecting to [[IP]]:25565");
    assert.equal(sanitizeLogLine("Connecting to [2001:db8::1]:25565"), "Connecting to [[IP]]:25565");
    assert.equal(sanitizeLogLine("Connecting to ::ffff:192.168.1.42"), "Connecting to [IP]");
    assert.equal(sanitizeLogLine("Connecting to fe80::1%eth0"), "Connecting to [IP]");
    assert.equal(
      sanitizeLogLine("[12:34:56] [main/INFO]: Loading Minecraft 1.21.4 via String::valueOf"),
      "[12:34:56] [main/INFO]: Loading Minecraft 1.21.4 via String::valueOf",
    );
    const javaMethodRefs =
      "at net.minecraft.Foo::bar Objects::equals List::copyOf Stream::add Function::apply";
    assert.equal(sanitizeLogLine(javaMethodRefs), javaMethodRefs);
  });

  it("handles empty and oversized lines safely", () => {
    assert.equal(sanitizeLogLine(""), "");
    assert.equal(sanitizeLogLine("x".repeat(9000)), "[已省略过长日志行]");
  });
});

describe("sanitizeLogText, filterLogsByInstance, and formatSanitizedLogs", () => {
  it("sanitizes multiline CRLF and LF text", () => {
    const text = "Line 1 /home/alice/a\r\nLine 2 Bearer topsecret\nLine 3 ok";
    assert.equal(
      sanitizeLogText(text),
      "Line 1 [用户目录]/a\nLine 2 [凭据已隐藏]\nLine 3 ok",
    );
  });

  it("filters logs by instanceId and returns all when selected is 'all'", () => {
    const entries = [
      { instanceId: "inst-1", versionId: "1.20.1", line: "a" },
      { instanceId: "inst-2", versionId: "1.21.1", line: "b" },
      { instanceId: "inst-1", versionId: "1.20.1", line: "c" },
    ];
    assert.equal(filterLogsByInstance(entries, "all").length, 3);
    assert.deepEqual(
      filterLogsByInstance(entries, "inst-1").map((e) => e.line),
      ["a", "c"],
    );
    assert.deepEqual(filterLogsByInstance(entries, "missing"), []);
  });

  it("formats and sanitizes both versionId and log line", () => {
    const out = formatSanitizedLogs([
      {
        instanceId: "inst-1",
        versionId: String.raw`C:\Users\Alice\v1`,
        line: "Session ID: mysecret",
      },
    ]);
    assert.equal(out, "[C:[用户目录]\\v1] [凭据已隐藏]");
  });
});
