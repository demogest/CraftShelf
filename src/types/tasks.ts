export type TaskStatus =
  | "queued"
  | "running"
  | "verifying"
  | "committing"
  | "paused"
  | "completed"
  | "cancelled"
  | "failed";

export interface TaskItemFailure {
  id: string;
  label: string;
  url?: string | null;
  destPath?: string | null;
  expectedSize?: number | null;
  expectedSha256?: string | null;
  expectedSha512?: string | null;
  expectedSha1?: string | null;
  expectedMd5?: string | null;
  errorCode: string;
  errorMessage: string;
  retryable: boolean;
  attempts: number;
}

export interface TaskSnapshot {
  taskId: string;
  kind: string;
  title: string;
  status: TaskStatus;
  current: number;
  total: number;
  label: string;
  stage?: string | null;
  detail?: string | null;
  speedBps?: number | null;
  cancellable: boolean;
  pausable: boolean;
  exclusiveKey?: string | null;
  failedItems: TaskItemFailure[];
  errorCode?: string | null;
  errorMessage?: string | null;
  createdAt: string;
  updatedAt: string;
  finishedAt?: string | null;
}

export type ProxyMode = "system" | "direct" | "custom";

export interface DownloadPolicy {
  maxConcurrency: number;
  speedLimitKbps: number | null;
  proxyMode: ProxyMode;
  customProxyUrl: string | null;
  enableResume: boolean;
  maxRetries: number;
}

export interface DownloadOutcome {
  destPath: string;
  bytesWritten: number;
  resumedFrom: number;
  fellBackToFull: boolean;
  sha1: string;
  md5: string;
  sha256: string;
  sha512: string;
  etag: string | null;
}

export interface FailedDownloadRecord {
  id: string;
  url: string;
  destPath: string;
  label: string;
  expectedSize: number | null;
  expectedHash: { algorithm: "sha1" | "md5" | "sha256" | "sha512"; value: string } | null;
  errorKind: "NetworkTimeout" | "Http4xx" | "Http5xx" | "HashMismatch" | "DiskIo" | "Cancelled" | "ProxyError";
  errorMessage: string;
  statusCode: number | null;
  retryable: boolean;
  attempts: number;
  failedAt: string;
}

export interface PlatformCapabilities {
  os: string;
  arch: string;
  supportTier: string;
  appUpdaterSupported: boolean;
  appUpdaterReason?: string | null;
  javaAutoInstallSupported: boolean;
  javaAutoInstallReason?: string | null;
  protocolHandlerSupported: boolean;
  mrpackAssociationSupported: boolean;
  credentialBackend: string;
}

export type DataDirRecoveryAction = "retry" | "relocate" | "use_default";

export interface DataDirRecoveryState {
  needsRecovery: boolean;
  configuredDir: string;
  defaultDir: string;
  activeDir: string;
  source: string;
  errorMessage: string;
  pointerFile?: string | null;
}
