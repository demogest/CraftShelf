import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  Edit3,
  ExternalLink,
  KeyRound,
  Loader2,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
  User,
  UserCheck,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../api/tauri";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import type { AccountSummary, DeviceCodeStartInfo, YggdrasilProfile, YggdrasilServer } from "../../types";
import {
  isMigrationLocked,
  MIGRATION_LOCK_MESSAGE,
  shouldBlockMicrosoftLogin,
} from "../../utils/migrationGuards";
import { PlayerAvatar } from "../PlayerAvatar";
import { Tooltip } from "../ui/Tooltip";

type AccountTab = "microsoft" | "offline" | "yggdrasil";

interface AccountManagerModalProps {
  initialTab?: AccountTab;
  onClose: () => void;
}

const AZURE_PORTAL_URL =
  "https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade";
const MOJANG_APPROVAL_URL = "https://aka.ms/AppRegInfo";

function formatCountdown(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${String(m).padStart(2, "0")}:${String(rem).padStart(2, "0")}`;
}

function getTokenStatusMeta(acc: AccountSummary): {
  label: string;
  className: string;
} {
  if (acc.accountType === "offline") {
    return {
      label: "本地离线",
      className: "bg-[var(--bg-elevated)] text-[var(--text-muted)] border-[var(--border-subtle)]",
    };
  }
  switch (acc.tokenStatus) {
    case "valid":
      return {
        label: "凭证有效",
        className: "bg-emerald-500/12 text-emerald-600 dark:text-emerald-300 border-emerald-500/25",
      };
    case "needs_refresh":
      return {
        label: acc.accountType === "yggdrasil" ? "启动时校验" : "启动自动续期",
        className: "bg-sky-500/12 text-sky-600 dark:text-sky-300 border-sky-500/25",
      };
    default:
      return {
        label: "需重新登录",
        className: "bg-amber-500/12 text-amber-700 dark:text-amber-300 border-amber-500/30",
      };
  }
}

function ExternalLoginForm({ busy, setBusy }: { busy: boolean; setBusy: (busy: boolean) => void }) {
  const [url, setUrl] = useState("");
  const [server, setServer] = useState<YggdrasilServer | null>(null);
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [profiles, setProfiles] = useState<YggdrasilProfile[]>([]);
  const [error, setError] = useState("");
  const pushToast = useAppStore((s) => s.pushToast);
  const loadAccounts = useAppStore((s) => s.loadAccounts);

  const submit = async (profileId?: string) => {
    if (busy || isMigrationLocked(useAppStore.getState().migrationPendingRestart)) return;
    setBusy(true);
    setError("");
    try {
      if (!server) {
        setServer(await api.discoverYggdrasilServer(url.trim()));
        return;
      }
      const result = await api.loginYggdrasilAccount(server, username.trim(), password, profileId);
      if ("availableProfiles" in result) {
        setProfiles(result.availableProfiles);
        return;
      }
      setPassword("");
      setProfiles([]);
      setUsername("");
      await loadAccounts();
      pushToast("success", `已登录 ${server.serverName}，当前角色为「${result.username}」`);
    } catch (err) {
      setPassword("");
      setProfiles([]);
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={(e) => { e.preventDefault(); void submit(); }} className="space-y-2.5">
      <fieldset disabled={busy} className="space-y-2.5 min-w-0">
        {!server ? (
          <>
            <div className="flex items-center justify-between gap-2">
              <label htmlFor="auth-server" className="text-xs font-medium">Yggdrasil / Blessing Skin 地址</label>
              <button
                type="button"
                className="btn btn-sm btn-ghost"
                onClick={() => { setUrl("https://littleskin.cn/api/yggdrasil/"); setError(""); }}
              >
                填入 LittleSkin
              </button>
            </div>
            <div className="flex gap-2">
              <input
                id="auth-server"
                className="input flex-1 min-w-0"
                placeholder="https://example.com/api/yggdrasil/"
                value={url}
                onChange={(e) => { setUrl(e.target.value); setError(""); }}
                autoComplete="off"
                spellCheck={false}
                maxLength={2048}
              />
              <button className="btn btn-primary shrink-0" disabled={!url.trim()}>
                {busy ? <Loader2 className="animate-spin" /> : <ShieldCheck />}
                探测服务器
              </button>
            </div>
            <p className="text-[11px] text-[var(--text-muted)]">
              支持自动发现 API 地址。首次启动会下载并校验 authlib-injector。
            </p>
          </>
        ) : (
          <>
            <div className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-elevated)] p-3">
              <div className="min-w-0 break-all">
                <p className="text-xs font-semibold">{server.serverName}</p>
                <p className="mt-1 text-[11px] text-[var(--text-secondary)] select-text" dir="ltr">{server.apiRoot}</p>
              </div>
              <button
                type="button"
                className="btn btn-sm btn-ghost shrink-0"
                onClick={() => { setServer(null); setPassword(""); setUsername(""); setProfiles([]); setError(""); }}
              >
                更换服务器
              </button>
            </div>
            {profiles.length > 0 ? (
              <>
                <p className="text-xs">选择要登录的角色</p>
                <div className="space-y-1 max-h-36 overflow-y-auto">
                  {profiles.map((profile) => (
                    <button
                      key={profile.id}
                      type="button"
                      onClick={() => void submit(profile.id)}
                      className="btn btn-secondary w-full justify-between"
                    >
                      <span className="truncate">{profile.name}</span>
                      <span className="text-[11px] font-mono text-[var(--text-muted)]">{profile.id.slice(0, 8)}</span>
                    </button>
                  ))}
                </div>
                <button type="button" className="btn btn-sm btn-ghost" onClick={() => { setProfiles([]); setPassword(""); }}>
                  返回登录
                </button>
              </>
            ) : (
              <>
                <p className="text-[11px] text-[var(--text-secondary)]">
                  请核对上方地址。仅输入该皮肤站的账号和密码，请勿使用微软密码。
                </p>
                <input
                  className="input w-full" aria-label="邮箱或用户名" placeholder="邮箱或用户名"
                  autoComplete="off" value={username} onChange={(e) => setUsername(e.target.value)}
                />
                <div className="flex gap-2">
                  <input
                    type="password" className="input flex-1 min-w-0" aria-label="皮肤站密码" placeholder="皮肤站密码"
                    autoComplete="off" value={password} onChange={(e) => setPassword(e.target.value)}
                  />
                  <button className="btn btn-primary shrink-0" disabled={!username.trim() || !password}>
                    {busy ? <Loader2 className="animate-spin" /> : <KeyRound />}
                    登录
                  </button>
                </div>
              </>
            )}
          </>
        )}
      </fieldset>
      {error && <p role="alert" className="text-xs break-words text-rose-500">{error}</p>}
    </form>
  );
}

export function AccountManagerModal({
  initialTab = "offline",
  onClose,
}: AccountManagerModalProps) {
  const accounts = useAppStore((s) => s.accounts);
  const msAuthConfig = useAppStore((s) => s.msAuthConfig);
  const msAuthConfigError = useAppStore((s) => s.msAuthConfigError);
  const avatarVersion = useAppStore((s) => s.avatarVersion);
  const loadAccounts = useAppStore((s) => s.loadAccounts);
  const loadMsAuthConfig = useAppStore((s) => s.loadMsAuthConfig);
  const setActiveAccount = useAppStore((s) => s.setActiveAccount);
  const createOfflineAccount = useAppStore((s) => s.createOfflineAccount);
  const updateOfflineAccount = useAppStore((s) => s.updateOfflineAccount);
  const deleteAccount = useAppStore((s) => s.deleteAccount);
  const setMsAuthClientId = useAppStore((s) => s.setMsAuthClientId);
  const refreshMicrosoftAccount = useAppStore((s) => s.refreshMicrosoftAccount);
  const bumpAvatarVersion = useAppStore((s) => s.bumpAvatarVersion);
  const pushToast = useAppStore((s) => s.pushToast);
  const migrationPendingRestart = useAppStore((s) => s.migrationPendingRestart);
  const migrationLocked = isMigrationLocked(migrationPendingRestart);

  const [addTab, setAddTab] = useState<AccountTab>(initialTab);
  const [externalBusy, setExternalBusy] = useState(false);
  const [offlineNameInput, setOfflineNameInput] = useState("");
  const [creatingOffline, setCreatingOffline] = useState(false);

  const [editingId, setEditingId] = useState<string | null>(null);
  const [editNameInput, setEditNameInput] = useState("");
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [refreshingId, setRefreshingId] = useState<string | null>(null);

  // Microsoft Device Code Login state
  const [startingLogin, setStartingLogin] = useState(false);
  const [deviceInfo, setDeviceInfo] = useState<DeviceCodeStartInfo | null>(null);
  const [remainingSec, setRemainingSec] = useState(0);
  const [stageLabel, setStageLabel] = useState("");
  const [loginError, setLoginError] = useState<string | null>(null);
  const [copiedCode, setCopiedCode] = useState(false);

  // Azure Client ID settings
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [clientIdInput, setClientIdInput] = useState(msAuthConfig?.customClientId ?? "");
  const [savingClientId, setSavingClientId] = useState(false);
  const [clientIdError, setClientIdError] = useState<string | null>(null);

  const pollingRef = useRef(false);

  useEffect(() => {
    void loadAccounts();
    void loadMsAuthConfig();
  }, [loadAccounts, loadMsAuthConfig]);

  useEffect(() => {
    if (msAuthConfig) {
      setClientIdInput(msAuthConfig.customClientId ?? "");
    }
  }, [msAuthConfig]);

  // Listen to backend auth progress stages
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    api
      .onMsAuthStage((evt) => {
        if (!disposed) {
          setStageLabel(evt.label);
        }
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Countdown timer for active Device Code
  useEffect(() => {
    if (!deviceInfo) return;
    const timer = window.setInterval(() => {
      setRemainingSec((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [deviceInfo]);

  // Cancel any in-flight device-code polling if modal unmounts
  useEffect(() => {
    return () => {
      if (pollingRef.current) {
        void api.cancelMicrosoftLogin().catch(() => {});
      }
    };
  }, []);

  const isBusyLogin = startingLogin || deviceInfo !== null || externalBusy;

  const handleClose = () => {
    if (externalBusy) return;
    if (pollingRef.current) {
      void api.cancelMicrosoftLogin().catch(() => {});
      pollingRef.current = false;
    }
    onClose();
  };

  useEscapeKey(handleClose, isBusyLogin);

  const offlineNameWarning = useMemo(() => {
    const trimmed = offlineNameInput.trim();
    if (!trimmed) return null;
    if (!/^[A-Za-z0-9_]{3,16}$/.test(trimmed)) {
      return "建议采用 3–16 位英文字母、数字或下划线，部分联机/模组服务器会校验标准玩家名格式。";
    }
    return null;
  }, [offlineNameInput]);

  const handleCreateOffline = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = offlineNameInput.trim();
    if (!trimmed || creatingOffline) return;
    setCreatingOffline(true);
    try {
      const created = await createOfflineAccount(trimmed);
      if (created) {
        setOfflineNameInput("");
      }
    } finally {
      setCreatingOffline(false);
    }
  };

  const handleSaveRename = async (acc: AccountSummary) => {
    const trimmed = editNameInput.trim();
    if (!trimmed || trimmed === acc.username) {
      setEditingId(null);
      return;
    }
    const ok = await updateOfflineAccount(acc.id, trimmed);
    if (ok) {
      setEditingId(null);
    }
  };

  const handleSaveClientId = async () => {
    setSavingClientId(true);
    setClientIdError(null);
    try {
      const res = await setMsAuthClientId(clientIdInput.trim() || null);
      if (!res.ok && res.error) {
        setClientIdError(res.error);
      }
    } finally {
      setSavingClientId(false);
    }
  };

  const handleStartMicrosoftLogin = async () => {
    if (shouldBlockMicrosoftLogin(useAppStore.getState().migrationPendingRestart)) {
      pushToast("info", MIGRATION_LOCK_MESSAGE);
      return;
    }
    setStartingLogin(true);
    setLoginError(null);
    setStageLabel("正在向微软申请登录设备码...");
    try {
      const info = await api.startMicrosoftLogin();
      setDeviceInfo(info);
      setRemainingSec(info.expiresIn);
      setStageLabel("请在浏览器输入下方设备码并确认登录...");
      setStartingLogin(false);

      if (shouldBlockMicrosoftLogin(useAppStore.getState().migrationPendingRestart)) {
        await api.cancelMicrosoftLogin().catch(() => {});
        setDeviceInfo(null);
        setStageLabel("");
        pushToast("info", MIGRATION_LOCK_MESSAGE);
        return;
      }

      pollingRef.current = true;
      try {
        const account = await api.pollMicrosoftLogin(
          info.deviceCode,
          info.interval,
          info.expiresIn,
        );
        pollingRef.current = false;
        setDeviceInfo(null);
        setStageLabel("");
        await loadAccounts();
        bumpAvatarVersion();
        pushToast("success", `微软正版账号「${account.username}」登录成功！`);
      } catch (pollErr) {
        pollingRef.current = false;
        setDeviceInfo(null);
        setStageLabel("");
        const msg = String(pollErr);
        if (msg.includes("已取消")) {
          pushToast("info", "已取消微软正版登录");
        } else {
          setLoginError(msg);
        }
      }
    } catch (startErr) {
      setStartingLogin(false);
      setStageLabel("");
      setLoginError(String(startErr));
    }
  };

  const handleCancelMicrosoftLogin = async () => {
    try {
      await api.cancelMicrosoftLogin();
    } catch {
      // ignore
    }
    pollingRef.current = false;
    setDeviceInfo(null);
    setStageLabel("");
  };

  const handleCopyCode = async (openBrowser: boolean) => {
    if (!deviceInfo) return;
    try {
      await navigator.clipboard.writeText(deviceInfo.userCode);
      setCopiedCode(true);
      window.setTimeout(() => setCopiedCode(false), 2000);
      if (!openBrowser) {
        pushToast("success", `已复制设备码 ${deviceInfo.userCode}`);
      }
    } catch {
      if (!openBrowser) {
        pushToast("info", `请手动复制设备码：${deviceInfo.userCode}`);
      }
    }
    if (openBrowser) {
      try {
        await api.openExternalUrl(deviceInfo.verificationUri);
        pushToast("info", "已复制设备码并在浏览器中打开微软登录页，粘贴代码即可授权");
      } catch (e) {
        pushToast("error", `打开浏览器失败: ${String(e)}`);
      }
    }
  };

  const handleCopyUuid = async (uuid: string) => {
    try {
      await navigator.clipboard.writeText(uuid);
      pushToast("success", "已复制玩家 UUID");
    } catch {
      // ignore clipboard errors
    }
  };

  const activateAccount = async (acc: AccountSummary) => {
    if (isMigrationLocked(useAppStore.getState().migrationPendingRestart)) return;
    if (acc.accountType !== "yggdrasil") return setActiveAccount(acc.id);
    try {
      const updated = await api.setActiveAccount(acc.id);
      useAppStore.setState({ accounts: updated });
      pushToast("success", `已切换为外置账号「${acc.username}」`);
    } catch (err) {
      pushToast("error", String(err));
    }
  };

  const handleRefreshAccount = async (acc: AccountSummary) => {
    if (refreshingId || isMigrationLocked(useAppStore.getState().migrationPendingRestart)) return;
    setRefreshingId(acc.id);
    try {
      if (acc.accountType === "yggdrasil") {
        const updated = await api.refreshYggdrasilAccount(acc.id);
        useAppStore.setState((s) => ({
          accounts: s.accounts.map((row) => row.id === acc.id ? { ...updated, isActive: row.isActive } : row),
        }));
        pushToast("success", `外置账号「${updated.username}」的凭证有效`);
      } else {
        await refreshMicrosoftAccount(acc.id);
      }
    } catch (err) {
      pushToast("error", String(err));
    } finally {
      setRefreshingId(null);
    }
  };

  const configured = msAuthConfig?.effectiveConfigured ?? false;
  const msAuthEnabled = msAuthConfig?.enabled ?? false;
  const msConfigLoading = msAuthConfig === null && msAuthConfigError === null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="account-manager-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !isBusyLogin) handleClose();
      }}
      className="modal-backdrop"
    >
      <div className="modal-panel max-w-xl">
        {/* Header */}
        <div className="modal-header">
          <div className="flex items-start gap-3 min-w-0">
            <div className="modal-icon">
              <UserCheck />
            </div>
            <div className="min-w-0">
              <h2 id="account-manager-title" className="modal-title">
                <span className="truncate">账号与登录管理</span>
              </h2>
              <p className="modal-subtitle">
                {msAuthEnabled
                  ? "管理微软正版、外置登录与离线账号"
                  : "管理外置登录与离线账号（当前构建暂未开放微软正版登录）"}
              </p>
            </div>
          </div>
          <Tooltip content={externalBusy ? "正在连接认证服务器" : isBusyLogin ? "取消登录并关闭" : "关闭 (Esc)"} side="bottom">
            <button type="button" disabled={externalBusy} aria-label="关闭" onClick={handleClose} className="modal-close">
              <X />
            </button>
          </Tooltip>
        </div>

        {/* Body */}
        <div className="modal-body space-y-5">
          {migrationLocked && (
            <div className="callout callout-warning text-[11px] leading-relaxed" role="status">
              <AlertTriangle className="shrink-0 mt-0.5" />
              <span>{MIGRATION_LOCK_MESSAGE}</span>
            </div>
          )}
          {/* ── Saved Accounts List ── */}
          <section className="space-y-2.5" aria-labelledby="saved-accounts-heading">
            <div className="flex items-center justify-between gap-2">
              <h3
                id="saved-accounts-heading"
                className="text-xs font-semibold text-[var(--text-primary)] flex items-center gap-1.5"
              >
                <ShieldCheck className="w-4 h-4 text-[var(--accent)]" />
                已保存账号
                <span className="badge tabular-nums">{accounts.length}</span>
              </h3>
              <span className="text-[11px] text-[var(--text-muted)]">点击账号卡片即可切换当前启动身份</span>
            </div>

            {accounts.length === 0 ? (
              <div className="callout text-xs">
                <User />
                <span>暂无已保存账号，请在下方添加账号。</span>
              </div>
            ) : (
              <div className="space-y-2 max-h-56 overflow-y-auto pr-0.5">
                {accounts.map((acc) => {
                  const isMs = acc.accountType === "microsoft";
                  const external = acc.accountType === "yggdrasil";
                  const blocked = migrationLocked || externalBusy || (isMs && !msAuthEnabled);
                  const statusMeta = getTokenStatusMeta(acc);
                  const isEditing = editingId === acc.id;
                  const isDeleting = deletingId === acc.id;
                  const isRefreshing = refreshingId === acc.id;

                  return (
                    <div
                      key={acc.id}
                      role="button"
                      tabIndex={blocked ? -1 : 0}
                      aria-disabled={blocked || undefined}
                      onClick={() => {
                        if (!isEditing && !isDeleting && !acc.isActive && !blocked) {
                          void activateAccount(acc);
                        }
                      }}
                      onKeyDown={(e) => {
                        if (e.target !== e.currentTarget) return;
                        if ((e.key === "Enter" || e.key === " ") && !acc.isActive && !blocked) {
                          e.preventDefault();
                          void activateAccount(acc);
                        }
                      }}
                      className={`p-3 rounded-xl border transition-colors flex items-center justify-between gap-3 ${
                        blocked
                          ? "bg-[var(--bg-elevated)] border-[var(--border-subtle)] opacity-70 cursor-not-allowed"
                          : acc.isActive
                            ? "bg-[var(--accent-soft)] border-[var(--accent-border)] cursor-pointer"
                            : "bg-[var(--bg-elevated)] border-[var(--border-subtle)] hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)] cursor-pointer"
                      }`}
                    >
                      <div className="flex items-center gap-3 min-w-0 flex-1">
                        <PlayerAvatar
                          uuid={acc.uuid}
                          username={acc.username}
                          accountType={acc.accountType}
                          hasAvatar={acc.hasAvatar}
                          size="md"
                          cacheKey={avatarVersion}
                        />
                        <div className="min-w-0 flex-1 space-y-1">
                          {isEditing ? (
                            <div
                              className="flex items-center gap-1.5"
                              onClick={(e) => e.stopPropagation()}
                            >
                              <input
                                type="text"
                                autoFocus
                                maxLength={32}
                                value={editNameInput}
                                onChange={(e) => setEditNameInput(e.target.value)}
                                onKeyDown={(e) => {
                                  if (e.key === "Enter") void handleSaveRename(acc);
                                  if (e.key === "Escape") setEditingId(null);
                                }}
                                aria-label="修改离线玩家名"
                                className="input input-sm flex-1 min-w-0"
                              />
                              <button
                                type="button"
                                onClick={() => void handleSaveRename(acc)}
                                className="btn btn-sm btn-primary"
                              >
                                保存
                              </button>
                              <button
                                type="button"
                                onClick={() => setEditingId(null)}
                                className="btn btn-sm btn-ghost"
                              >
                                取消
                              </button>
                            </div>
                          ) : (
                            <div className="flex items-center gap-1.5 flex-wrap min-w-0">
                              <span className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                                {acc.username}
                              </span>
                              <span
                                className={`badge text-[10px] font-semibold ${
                                  isMs
                                    ? "bg-emerald-500/15 text-emerald-600 dark:text-emerald-300 border-emerald-500/30"
                                    : ""
                                }`}
                              >
                                {isMs ? "微软正版" : external ? "外置登录" : "离线"}
                              </span>
                              {acc.isActive && (
                                <span className="badge badge-accent text-[10px]">
                                  <Check className="w-2.5 h-2.5" />
                                  当前使用
                                </span>
                              )}
                            </div>
                          )}

                          {external && (
                            <p className="truncate text-[11px] text-[var(--text-secondary)]" title={acc.authServerUrl ?? undefined}>
                              {acc.authServerName} · {acc.authServerUrl}
                            </p>
                          )}
                          <div
                            className="flex items-center gap-2 flex-wrap text-[11px] text-[var(--text-muted)]"
                            onClick={(e) => e.stopPropagation()}
                          >
                            <Tooltip content={`点击复制完整 UUID：${acc.uuid}`}>
                              <button
                                type="button"
                                onClick={() => void handleCopyUuid(acc.uuid)}
                                className="font-mono text-[10px] hover:text-[var(--text-primary)] transition-colors inline-flex items-center gap-1"
                              >
                                <span>{acc.uuid.slice(0, 8)}...{acc.uuid.slice(-4)}</span>
                                <Copy className="w-2.5 h-2.5 opacity-60" />
                              </button>
                            </Tooltip>
                            <span
                              className={`inline-flex items-center px-1.5 py-0.5 rounded-md border text-[10px] font-medium ${statusMeta.className}`}
                            >
                              {statusMeta.label}
                            </span>
                          </div>
                        </div>
                      </div>

                      {/* Account row actions */}
                      <div
                        className="flex items-center gap-1 shrink-0"
                        onClick={(e) => e.stopPropagation()}
                      >
                        {external ? (
                          <Tooltip content={migrationLocked ? MIGRATION_LOCK_MESSAGE : "校验并按需刷新外置登录凭证"}>
                            <button
                              type="button"
                              aria-label="刷新外置账号凭证"
                              disabled={migrationLocked || !!refreshingId || isBusyLogin}
                              onClick={() => void handleRefreshAccount(acc)}
                              className="btn-icon disabled:opacity-40"
                            >
                              <RefreshCw className={`!w-3.5 !h-3.5 ${isRefreshing ? "animate-spin text-[var(--accent)]" : ""}`} />
                            </button>
                          </Tooltip>
                        ) : isMs ? (
                          <Tooltip
                            content={
                              migrationLocked
                                ? MIGRATION_LOCK_MESSAGE
                                : !msAuthEnabled
                                  ? "当前构建暂未开放微软正版登录，无法刷新或使用此账号"
                                  : acc.tokenStatus === "relogin_required"
                                    ? "凭证已失效，请在下方重新登录该微软账号"
                                    : "刷新微软登录凭证、正版昵称与皮肤"
                            }
                          >
                            <span className="inline-flex">
                              <button
                                type="button"
                                disabled={!msAuthEnabled || isRefreshing || isBusyLogin || migrationLocked}
                                aria-label="刷新微软账号凭证"
                                onClick={() => {
                                  if (!msAuthEnabled || migrationLocked) return;
                                  if (acc.tokenStatus === "relogin_required") {
                                    setAddTab("microsoft");
                                    if (configured) void handleStartMicrosoftLogin();
                                  } else {
                                    void handleRefreshAccount(acc);
                                  }
                                }}
                                className="btn-icon disabled:opacity-40"
                              >
                                <RefreshCw
                                  className={`!w-3.5 !h-3.5 ${isRefreshing ? "animate-spin text-[var(--accent)]" : ""}`}
                                />
                              </button>
                            </span>
                          </Tooltip>
                        ) : (
                          !isEditing && (
                            <Tooltip content="重命名离线玩家名">
                              <button
                                type="button"
                                aria-label="重命名离线账号"
                                onClick={() => {
                                  setEditingId(acc.id);
                                  setEditNameInput(acc.username);
                                }}
                                className="btn-icon"
                              >
                                <Edit3 className="!w-3.5 !h-3.5" />
                              </button>
                            </Tooltip>
                          )
                        )}

                        {isDeleting ? (
                          <div className="flex items-center gap-1 pl-2 pr-0.5 h-7 rounded-lg bg-rose-500/10 border border-rose-500/30 text-[11px]">
                            <button
                              type="button"
                              disabled={migrationLocked || isRefreshing || externalBusy}
                              onClick={() => {
                                setDeletingId(null);
                                void deleteAccount(acc.id);
                              }}
                              className="btn btn-danger h-6 px-2 rounded-md text-[11px]"
                            >
                              确认移除
                            </button>
                            <button
                              type="button"
                              onClick={() => setDeletingId(null)}
                              className="btn btn-ghost h-6 px-2 rounded-md text-[11px]"
                            >
                              取消
                            </button>
                          </div>
                        ) : (
                          <Tooltip content="移除该账号">
                            <button
                              type="button"
                              aria-label="移除该账号"
                              disabled={migrationLocked || isRefreshing || externalBusy}
                              onClick={() => setDeletingId(acc.id)}
                              className="btn-icon hover:!text-rose-500 hover:!bg-rose-500/10"
                            >
                              <Trash2 className="!w-3.5 !h-3.5" />
                            </button>
                          </Tooltip>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          {/* ── Add Account Section ── */}
          <section
            className="space-y-3 pt-4 border-t border-[var(--border-subtle)]"
            aria-labelledby="add-account-heading"
          >
            <div className="flex items-center justify-between gap-2">
              <h3
                id="add-account-heading"
                className="text-xs font-semibold text-[var(--text-primary)] flex items-center gap-1.5"
              >
                <Plus className="w-4 h-4 text-[var(--accent)]" />
                添加新账号
              </h3>
              <div
                role="tablist"
                aria-label="账号类型"
                className="inline-flex p-0.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[11px]"
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={addTab === "offline"}
                  disabled={isBusyLogin}
                  onClick={() => setAddTab("offline")}
                  className={`px-2.5 py-1 rounded-md font-medium transition-colors ${
                    addTab === "offline"
                      ? "bg-[var(--bg-surface)] text-[var(--text-primary)] shadow-[var(--shadow-sm)]"
                      : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  离线模式
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={addTab === "yggdrasil"}
                  disabled={isBusyLogin || migrationLocked}
                  onClick={() => setAddTab("yggdrasil")}
                  className={`px-2.5 py-1 rounded-md font-medium transition-colors ${
                    addTab === "yggdrasil"
                      ? "bg-[var(--bg-surface)] text-[var(--text-primary)] shadow-[var(--shadow-sm)]"
                      : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  外置登录
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={addTab === "microsoft"}
                  disabled={isBusyLogin}
                  onClick={() => setAddTab("microsoft")}
                  className={`px-2.5 py-1 rounded-md font-medium transition-colors inline-flex items-center gap-1 ${
                    addTab === "microsoft"
                      ? "bg-[var(--bg-surface)] text-[var(--text-primary)] shadow-[var(--shadow-sm)]"
                      : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  <span>微软正版登录</span>
                  {msAuthConfig && !msAuthEnabled && (
                    <span className="px-1 rounded text-[9px] font-semibold bg-amber-500/15 text-amber-600 dark:text-amber-300">
                      未开放
                    </span>
                  )}
                </button>
              </div>
            </div>

            {addTab === "yggdrasil" ? (
              !migrationLocked && <ExternalLoginForm busy={externalBusy} setBusy={setExternalBusy} />
            ) : addTab === "microsoft" ? (
              msConfigLoading ? (
                <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center gap-2 text-xs text-[var(--text-secondary)]">
                  <Loader2 className="w-4 h-4 animate-spin shrink-0 text-[var(--accent)]" />
                  <span>正在读取微软登录配置状态...</span>
                </div>
              ) : msAuthConfigError && !msAuthConfig ? (
                <div className="p-3.5 rounded-xl bg-rose-500/8 border border-rose-500/25 flex items-start justify-between gap-3">
                  <div className="space-y-1 min-w-0">
                    <div className="text-xs font-semibold text-rose-600 dark:text-rose-400">
                      无法读取微软登录配置状态
                    </div>
                    <p className="text-[11px] leading-relaxed text-[var(--text-secondary)] break-words">
                      {msAuthConfigError}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => void loadMsAuthConfig()}
                    className="btn btn-sm btn-ghost shrink-0"
                  >
                    重试
                  </button>
                </div>
              ) : !msAuthEnabled ? (
                <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-start gap-2.5">
                  <ShieldCheck className="w-4 h-4 text-amber-500 shrink-0 mt-0.5" />
                  <div className="space-y-1 min-w-0">
                    <div className="text-xs font-semibold text-[var(--text-primary)]">
                      当前构建暂未开放微软正版登录
                    </div>
                    <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                      当前版本未启用微软正版登录功能，请切换到「离线模式」创建和管理启动账号。
                    </p>
                  </div>
                </div>
              ) : (
              <div className="space-y-3">
                {!configured ? (
                  <div className="p-3.5 rounded-xl bg-amber-500/8 border border-amber-500/25 space-y-3">
                    <div className="flex items-start gap-2.5">
                      <KeyRound className="w-4 h-4 text-amber-600 dark:text-amber-400 shrink-0 mt-0.5" />
                      <div className="space-y-1 min-w-0">
                        <div className="text-xs font-semibold text-[var(--text-primary)]">
                          需要先配置微软 Azure Client ID
                        </div>
                        <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                          微软与 Mojang 要求第三方启动器使用通过审核的 Azure Entra ID 应用才能调用正版登录接口。
                        </p>
                        <ol className="text-[11px] leading-relaxed text-[var(--text-secondary)] list-decimal pl-4 space-y-0.5">
                          <li>
                            前往{" "}
                            <button
                              type="button"
                              onClick={() => void api.openExternalUrl(AZURE_PORTAL_URL)}
                              className="text-[var(--accent-text)] hover:underline inline-flex items-center gap-0.5"
                            >
                              Azure 应用注册
                              <ExternalLink className="w-2.5 h-2.5" />
                            </button>{" "}
                            新建仅限个人微软账号的应用，并在「身份验证」中开启「允许公共客户端流」。
                          </li>
                          <li>
                            通过{" "}
                            <button
                              type="button"
                              onClick={() => void api.openExternalUrl(MOJANG_APPROVAL_URL)}
                              className="text-[var(--accent-text)] hover:underline inline-flex items-center gap-0.5"
                            >
                              Mojang 应用审批表单
                              <ExternalLink className="w-2.5 h-2.5" />
                            </button>{" "}
                            提交该应用 Client ID 获取 Minecraft Services 调用白名单。
                          </li>
                          <li>将获批的 UUID 格式 Client ID 填入下方并保存，即可使用正版登录。</li>
                        </ol>
                      </div>
                    </div>

                    <div className="flex items-center gap-2">
                      <input
                        type="text"
                        value={clientIdInput}
                        onChange={(e) => {
                          setClientIdInput(e.target.value);
                          setClientIdError(null);
                        }}
                        placeholder="粘贴 Azure Application (client) ID（UUID 格式）"
                        aria-label="Azure Client ID"
                        className="input flex-1 min-w-0 font-mono text-[11px]"
                      />
                      <Tooltip content={migrationLocked ? MIGRATION_LOCK_MESSAGE : null}>
                        <span className="inline-flex shrink-0">
                          <button
                            type="button"
                            disabled={savingClientId || migrationLocked || !clientIdInput.trim()}
                            onClick={() => void handleSaveClientId()}
                            className="btn btn-primary shrink-0"
                          >
                            {savingClientId ? <Loader2 className="animate-spin" /> : <Check />}
                            保存配置
                          </button>
                        </span>
                      </Tooltip>
                    </div>
                    {clientIdError && (
                      <p className="text-[11px] text-rose-500">{clientIdError}</p>
                    )}
                  </div>
                ) : deviceInfo ? (
                  <div className="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--accent-border)] space-y-3.5 animate-fade-in">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-xs font-semibold text-[var(--text-primary)] flex items-center gap-1.5">
                        <Loader2 className="w-3.5 h-3.5 animate-spin text-[var(--accent)]" />
                        微软设备码授权进行中
                      </span>
                      <span className="badge font-mono tabular-nums text-[11px]">
                        剩余 {formatCountdown(remainingSec)}
                      </span>
                    </div>

                    <div className="flex flex-col items-center justify-center gap-2 py-3 px-4 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)]">
                      <span className="text-[11px] text-[var(--text-muted)]">
                        请在微软登录页面输入以下 8 位一次性设备码
                      </span>
                      <div className="text-2xl font-mono font-bold tracking-[0.2em] text-[var(--accent-text)] select-all">
                        {deviceInfo.userCode}
                      </div>
                      <span className="text-[11px] font-mono text-[var(--text-muted)]">
                        {deviceInfo.verificationUri}
                      </span>
                    </div>

                    <div className="flex items-center gap-2 flex-wrap">
                      <button
                        type="button"
                        onClick={() => void handleCopyCode(true)}
                        className="btn btn-primary flex-1"
                      >
                        <ExternalLink />
                        复制代码并打开微软登录页
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleCopyCode(false)}
                        className="btn btn-secondary shrink-0"
                      >
                        {copiedCode ? <Check className="text-emerald-500" /> : <Copy />}
                        {copiedCode ? "已复制" : "仅复制"}
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleCancelMicrosoftLogin()}
                        className="btn btn-ghost shrink-0"
                      >
                        取消登录
                      </button>
                    </div>

                    {stageLabel && (
                      <div className="text-[11px] text-[var(--text-secondary)] flex items-center gap-1.5">
                        <CheckCircle2 className="w-3.5 h-3.5 text-[var(--accent)] shrink-0" />
                        <span>{stageLabel}</span>
                      </div>
                    )}
                  </div>
                ) : (
                  <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-between gap-3">
                    <div className="space-y-0.5 min-w-0">
                      <div className="text-xs font-semibold text-[var(--text-primary)]">
                        使用微软账号（OAuth 设备码）安全登录
                      </div>
                      <p className="text-[11px] text-[var(--text-secondary)] leading-relaxed">
                        通过系统默认浏览器完成授权，凭证经 Windows DPAPI 加密存储在本地，启动游戏时自动无感续期。
                      </p>
                    </div>
                    <Tooltip content={migrationLocked ? MIGRATION_LOCK_MESSAGE : null}>
                      <span className="inline-flex shrink-0">
                        <button
                          type="button"
                          disabled={startingLogin || migrationLocked}
                          onClick={() => void handleStartMicrosoftLogin()}
                          className="btn btn-primary shrink-0"
                        >
                          {startingLogin ? <Loader2 className="animate-spin" /> : <ShieldCheck />}
                          {startingLogin ? "获取设备码..." : "微软正版登录"}
                        </button>
                      </span>
                    </Tooltip>
                  </div>
                )}

                {loginError && (
                  <div className="callout bg-rose-500/8 border-rose-500/25 text-rose-600 dark:text-rose-300 text-[11px] leading-relaxed items-start">
                    <AlertTriangle className="shrink-0 mt-0.5" />
                    <span className="flex-1 break-words">{loginError}</span>
                  </div>
                )}

                {/* Collapsible Advanced Client ID Config */}
                <div className="pt-1">
                  <button
                    type="button"
                    onClick={() => setShowAdvanced((v) => !v)}
                    className="inline-flex items-center gap-1 text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] transition-colors"
                  >
                    {showAdvanced ? (
                      <ChevronDown className="w-3.5 h-3.5" />
                    ) : (
                      <ChevronRight className="w-3.5 h-3.5" />
                    )}
                    <span>高级设置：Azure Client ID 配置</span>
                    <span className="badge text-[10px] ml-1">
                      {msAuthConfig?.reason === "invalid"
                        ? "格式无效"
                        : msAuthConfig?.source === "custom"
                          ? "已自定义"
                          : msAuthConfig?.source === "builtin"
                            ? "使用内置"
                            : "未配置"}
                    </span>
                  </button>

                  {showAdvanced && (
                    <div className="mt-2 p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2 animate-fade-in">
                      <p className="text-[11px] text-[var(--text-secondary)] leading-relaxed">
                        {msAuthConfig?.hasBuiltinClientId
                          ? "当前构建已内置官方 Client ID。如需使用自己的 Azure 应用，可在下方覆盖；留空保存则恢复默认。"
                          : "当前开发/自编译版本未内置 Client ID，请填入通过 Mojang 审批的 Azure Application (client) ID。"}
                      </p>
                      <div className="flex items-center gap-2">
                        <input
                          type="text"
                          value={clientIdInput}
                          onChange={(e) => {
                            setClientIdInput(e.target.value);
                            setClientIdError(null);
                          }}
                          placeholder="例如：12345678-1234-1234-1234-1234567890ab"
                          aria-label="自定义 Azure Client ID"
                          className="input flex-1 min-w-0 font-mono text-[11px]"
                        />
                        <Tooltip content={migrationLocked ? MIGRATION_LOCK_MESSAGE : null}>
                          <span className="inline-flex shrink-0">
                            <button
                              type="button"
                              disabled={savingClientId || migrationLocked}
                              onClick={() => void handleSaveClientId()}
                              className="btn btn-secondary shrink-0"
                            >
                              {savingClientId ? <Loader2 className="animate-spin" /> : "保存"}
                            </button>
                          </span>
                        </Tooltip>
                        {msAuthConfig?.customClientId && (
                          <Tooltip content={migrationLocked ? MIGRATION_LOCK_MESSAGE : null}>
                            <span className="inline-flex shrink-0">
                              <button
                                type="button"
                                disabled={savingClientId || migrationLocked}
                                onClick={() => {
                                  setClientIdInput("");
                                  void setMsAuthClientId(null);
                                }}
                                className="btn btn-ghost shrink-0 text-rose-500"
                              >
                                清除
                              </button>
                            </span>
                          </Tooltip>
                        )}
                      </div>
                      {clientIdError && (
                        <p className="text-[11px] text-rose-500">{clientIdError}</p>
                      )}
                    </div>
                  )}
                </div>
              </div>
              )
            ) : (
              <form onSubmit={(e) => void handleCreateOffline(e)} className="space-y-2.5">
                <div className="flex items-center gap-2">
                  <input
                    type="text"
                    maxLength={32}
                    value={offlineNameInput}
                    onChange={(e) => setOfflineNameInput(e.target.value)}
                    placeholder="输入离线玩家名（例如 Steve）"
                    aria-label="离线玩家名"
                    className="input flex-1 min-w-0"
                  />
                  <Tooltip content={migrationLocked ? MIGRATION_LOCK_MESSAGE : null}>
                    <span className="inline-flex shrink-0">
                      <button
                        type="submit"
                        disabled={creatingOffline || migrationLocked || !offlineNameInput.trim()}
                        className="btn btn-primary shrink-0"
                      >
                        {creatingOffline ? <Loader2 className="animate-spin" /> : <Plus />}
                        添加并使用
                      </button>
                    </span>
                  </Tooltip>
                </div>
                {offlineNameWarning ? (
                  <p className="text-[11px] text-amber-600 dark:text-amber-300 flex items-center gap-1">
                    <AlertTriangle className="w-3 h-3 shrink-0" />
                    <span>{offlineNameWarning}</span>
                  </p>
                ) : (
                  <p className="field-hint">
                    离线账号按标准 Minecraft OfflinePlayer 算法生成固定 UUID，适合单人游玩与局域网联机。
                  </p>
                )}
              </form>
            )}
          </section>
        </div>

        {/* Footer */}
        <div className="modal-footer">
          <button type="button" disabled={externalBusy} onClick={handleClose} className="btn btn-ghost">
            {externalBusy ? "正在连接认证服务器…" : isBusyLogin ? "取消登录并关闭" : "关闭"}
          </button>
        </div>
      </div>
    </div>
  );
}
