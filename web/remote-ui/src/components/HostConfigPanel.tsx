import React, { useEffect, useState } from "react";
import QRCode from "qrcode";
import {
  STANDARD_CONTROL_PERMISSIONS,
  VIEW_ONLY_PERMISSIONS,
  summarizePermissionsCompact,
  summarizePermissionsNatural,
  upgradePermissionsToController,
  type ConnectionProfile,
  type SessionPermissions,
  type SessionRole,
} from "../types/protocol";
import {
  openLocalFolder,
  pickNativeFiles,
  pickNativeFolder,
  type ActiveInviteDto,
  type ActiveSessionDto,
  type HostStatusSnapshot,
  type HostUiConfig,
  type PendingRequestDto,
  type SessionHistoryEntryDto,
  type TrustedDeviceDto,
} from "../lib/hostManager";
import { buildInviteLink } from "../lib/inviteLink";
import {
  formatHistoryAuthMethod,
  formatHistoryDuration,
  formatHistoryOutcome,
  formatHistoryPermissions,
  formatHistoryTime,
} from "../lib/sessionHistory";

interface Props {
  config: HostUiConfig;
  status: HostStatusSnapshot | null;
  cloudPreset?: Partial<ConnectionProfile> | null;
  busy: boolean;
  errorText: string;
  focusApprovalSessionId?: string | null;
  showOnboarding?: boolean;
  onDismissOnboarding?: () => void;
  onStartOrRestart: (cfg: HostUiConfig) => void;
  onSaveOnly: (cfg: HostUiConfig) => void;
  onStop: () => void;
  onSetInputPolicy: (
    disableMouse: boolean,
    disableKeyboard: boolean,
    allowMultiClient: boolean,
    maxClients: number,
    requireApproval?: boolean,
    multiControllerCollab?: boolean,
    resumeWindowSecs?: number
  ) => void;
  onApproveSession: (
    sessionId: string,
    role: SessionRole,
    permissions: SessionPermissions,
    trustDevice: boolean,
    unattendedAllowed?: boolean
  ) => void;
  onRejectSession: (sessionId: string) => void;
  onUpdateSessionPermissions: (
    sessionId: string,
    role: SessionRole,
    permissions: SessionPermissions
  ) => void;
  onDenyControlRequest: (sessionId: string) => void;
  onKickSession: (sessionId: string) => void;
  onKickAllSessions: () => void;
  onSetInputPaused: (paused: boolean) => void;
  onCreateInvite: (
    label: string,
    role: SessionRole,
    permissions: SessionPermissions,
    ttlSecs: number,
    singleUse: boolean
  ) => void;
  onRevokeInvite: (inviteId: string) => void;
  onTrustActiveSession: (sessionId: string) => void;
  onRenameTrustedDevice: (deviceKeyId: string, name: string) => void;
  onUpdateTrustedDevicePolicy: (
    deviceKeyId: string,
    role: SessionRole,
    permissions: SessionPermissions,
    unattendedAllowed: boolean
  ) => void;
  onRemoveTrustedDevice: (deviceKeyId: string) => void;
  onUpdateFileScope: (receiveDir: string, sharedPaths: string[]) => void;
  onClearSessionHistory: () => void;
  onGeneratePassword: () => Promise<string>;
  onCopyText: (text: string, label: string) => void;
}

type HostModal =
  | null
  | "identity"
  | "server"
  | "logs"
  | "qr"
  | "unattended_confirm";
type HostSubTab = "share" | "devices" | "settings";

function formatPlatformLabel(raw: string): string {
  const low = raw.toLowerCase();
  if (low === "android") return "Android 手机";
  if (low === "windows") return "Windows 电脑";
  if (low === "macos") return "macOS 电脑";
  if (low === "linux") return "Linux 设备";
  return raw || "远程设备";
}

function summarizePermissions(p: SessionPermissions): string {
  return formatHistoryPermissions(p);
}

function formatRemaining(expiresAtMs: number, nowMs: number): string {
  const sec = Math.max(0, Math.ceil((expiresAtMs - nowMs) / 1000));
  if (sec < 60) return `${sec}秒`;
  const mins = Math.floor(sec / 60);
  const remSec = sec % 60;
  if (mins < 60) return `${mins}分${remSec > 0 ? `${remSec}秒` : ""}`;
  const hrs = Math.floor(mins / 60);
  const remMin = mins % 60;
  return `${hrs}小时${remMin > 0 ? `${remMin}分` : ""}`;
}

function formatTimeShort(tsMs: number): string {
  return formatHistoryTime(tsMs);
}

export const HostConfigPanel: React.FC<Props> = ({
  config,
  status,
  cloudPreset,
  busy,
  errorText,
  focusApprovalSessionId,
  showOnboarding,
  onDismissOnboarding,
  onStartOrRestart,
  onSaveOnly,
  onStop,
  onSetInputPolicy,
  onApproveSession,
  onRejectSession,
  onUpdateSessionPermissions,
  onDenyControlRequest,
  onKickSession,
  onKickAllSessions,
  onSetInputPaused,
  onCreateInvite,
  onRevokeInvite,
  onTrustActiveSession,
  onRenameTrustedDevice,
  onUpdateTrustedDevicePolicy,
  onRemoveTrustedDevice,
  onUpdateFileScope,
  onClearSessionHistory,
  onGeneratePassword,
  onCopyText,
}) => {
  const [draft, setDraft] = useState<HostUiConfig>(config);
  const [dirty, setDirty] = useState(false);
  const [subTab, setSubTab] = useState<HostSubTab>("share");
  const [activeModal, setActiveModal] = useState<HostModal>(null);
  const [showPwd, setShowPwd] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [approvalPermDrafts, setApprovalPermDrafts] = useState<
    Record<string, SessionPermissions>
  >({});
  const [trustOnApprove, setTrustOnApprove] = useState<Record<string, boolean>>(
    {}
  );
  const [unattendedOnApprove, setUnattendedOnApprove] = useState<
    Record<string, boolean>
  >({});

  // Temporary Invite Creator State (PRIV-03 & AUTH-05: minimal defaults, extras opt-in)
  const [inviteRole, setInviteRole] = useState<SessionRole>("controller");
  const [inviteTtlSecs, setInviteTtlSecs] = useState<number>(1800);
  const [inviteSingleUse, setInviteSingleUse] = useState<boolean>(true);
  const [inviteAllowClipboard, setInviteAllowClipboard] =
    useState<boolean>(false);
  const [inviteAllowAudio, setInviteAllowAudio] = useState<boolean>(false);
  const [inviteAllowFiles, setInviteAllowFiles] = useState<boolean>(false);
  const [inviteLabel, setInviteLabel] = useState<string>("");
  const [selectedQrInviteId, setSelectedQrInviteId] = useState<string | null>(
    null
  );
  const [qrSvgHtml, setQrSvgHtml] = useState<string>("");
  const [autoOpenLatestQr, setAutoOpenLatestQr] = useState(false);

  // Trusted device inline rename & policy editor state (PRIV-04 & AUTH-06)
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [editingPolicyId, setEditingPolicyId] = useState<string | null>(null);
  const [policyDraft, setPolicyDraft] = useState<{
    role: SessionRole;
    permissions: SessionPermissions;
    unattendedAllowed: boolean;
  } | null>(null);

  // Host session history expand state (HIST-01)
  const [expandedHistoryId, setExpandedHistoryId] = useState<string | null>(null);
  const [showAllHistory, setShowAllHistory] = useState(false);

  const [identityDraft, setIdentityDraft] = useState({
    deviceId: config.deviceId,
    password: config.password,
  });
  const [serverDraft, setServerDraft] = useState({
    serverUrl: config.serverUrl,
    serverToken: config.serverToken,
    certFingerprint: config.certFingerprint,
    insecureTls: config.insecureTls,
  });

  useEffect(() => {
    if (!dirty) {
      setDraft(config);
    }
  }, [config, dirty]);

  const pendingRequests: PendingRequestDto[] = status?.pendingRequests ?? [];
  const activeSessions: ActiveSessionDto[] = status?.activeSessions ?? [];
  const activeInvites: ActiveInviteDto[] = status?.activeInvites ?? [];
  const trustedDevices: TrustedDeviceDto[] = status?.trustedDevices ?? [];
  const recentHistory: SessionHistoryEntryDto[] = status?.recentHistory ?? [];
  const fileScope = status?.fileScope ?? {
    receiveDir: "",
    sharedEntries: [],
  };

  useEffect(() => {
    if (pendingRequests.length === 0 && activeInvites.length === 0) return;
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [pendingRequests.length, activeInvites.length]);

  const selectedQrInvite =
    activeInvites.find((i) => i.inviteId === selectedQrInviteId) ?? null;

  const effectiveDeviceId = status?.deviceId || draft.deviceId;
  const effectiveServerUrl =
    status?.serverUrl || draft.serverUrl || cloudPreset?.serverUrl || "";

  const makeInviteUri = (inv: ActiveInviteDto): string =>
    buildInviteLink({
      serverUrl: effectiveServerUrl,
      deviceId: effectiveDeviceId,
      inviteToken: inv.inviteToken,
      hostName: effectiveDeviceId,
      role: inv.role,
      permissions: inv.permissions,
      expiresAtMs: inv.expiresAtMs,
      certFingerprint: draft.certFingerprint || cloudPreset?.certFingerprint,
      serverToken: draft.serverToken || cloudPreset?.serverToken,
    });

  // NOTIFY-01 #3: Scroll directly to the focused pending approval card when opened from notification/tray.
  useEffect(() => {
    if (!focusApprovalSessionId) return;
    const el = document.getElementById(`approval-card-${focusApprovalSessionId}`);
    if (el) {
      el.scrollIntoView({ behavior: "smooth", block: "center" });
    }
  }, [focusApprovalSessionId, pendingRequests.length]);

  useEffect(() => {
    if (autoOpenLatestQr && activeInvites.length > 0) {
      setAutoOpenLatestQr(false);
      setSelectedQrInviteId(activeInvites[0].inviteId);
      setActiveModal("qr");
    }
  }, [autoOpenLatestQr, activeInvites]);

  useEffect(() => {
    if (activeModal !== "qr" || !selectedQrInvite) {
      setQrSvgHtml("");
      return;
    }
    const uri = makeInviteUri(selectedQrInvite);
    let cancelled = false;
    QRCode.toString(uri, {
      type: "svg",
      margin: 1,
      width: 210,
      errorCorrectionLevel: "M",
      color: { dark: "#0f172a", light: "#ffffff" },
    })
      .then((svg) => {
        if (!cancelled) setQrSvgHtml(svg);
      })
      .catch(() => {
        if (!cancelled) setQrSvgHtml("");
      });
    return () => {
      cancelled = true;
    };
  }, [activeModal, selectedQrInvite?.inviteId, effectiveServerUrl, effectiveDeviceId]);

  const update = <K extends keyof HostUiConfig>(key: K, val: HostUiConfig[K]) => {
    setDraft((prev) => ({ ...prev, [key]: val }));
    setDirty(true);
  };

  const getDraftPerms = (req: PendingRequestDto): SessionPermissions =>
    approvalPermDrafts[req.sessionId] ??
    req.requestedPermissions ?? { ...STANDARD_CONTROL_PERMISSIONS };

  const toggleDraftPerm = (
    req: PendingRequestDto,
    key: keyof SessionPermissions
  ) => {
    setApprovalPermDrafts((prev) => {
      const cur =
        prev[req.sessionId] ??
        req.requestedPermissions ?? { ...STANDARD_CONTROL_PERMISSIONS };
      return {
        ...prev,
        [req.sessionId]: {
          ...cur,
          [key]: !cur[key],
          view: true,
        },
      };
    });
  };

  const running = Boolean(status?.running);
  const online = Boolean(status?.online);
  const inSession = Boolean(status?.inSession || activeSessions.length > 0);
  const binFound = status ? status.hostBinaryFound : true;
  const mouseDisabled = Boolean(
    status ? status.disableRemoteMouse : draft.disableRemoteMouse
  );
  const keyboardDisabled = Boolean(
    status ? status.disableRemoteKeyboard : draft.disableRemoteKeyboard
  );
  const allowMultiClient = Boolean(
    status ? status.allowMultiClient : (draft.allowMultiClient ?? true)
  );
  const maxClients = (status ? status.maxClients : draft.maxClients) || 4;
  const requireApproval = Boolean(
    status ? status.requireApproval : (draft.requireApproval ?? true)
  );
  const multiControllerCollab = Boolean(
    status ? status.multiControllerCollab : (draft.multiControllerCollab ?? false)
  );
  const resumeWindowSecs =
    status?.resumeWindowSecs ?? draft.resumeWindowSecs ?? 240;
  const inputPaused = Boolean(status?.inputPaused);
  const activeClients = Math.max(status?.activeClients ?? 0, activeSessions.length);
  const anyInputBlocked = mouseDisabled || keyboardDisabled;
  const canIssueInvites = running || Boolean(status?.elevatedServiceRunning);

  const handleToggleInputPolicy = (
    nextMouse: boolean,
    nextKeyboard: boolean,
    nextMulti = allowMultiClient,
    nextMax = maxClients,
    nextApproval = requireApproval,
    nextCollab = multiControllerCollab,
    nextResumeWindowSecs = resumeWindowSecs
  ) => {
    setDraft((prev) => ({
      ...prev,
      disableRemoteMouse: nextMouse,
      disableRemoteKeyboard: nextKeyboard,
      allowMultiClient: nextMulti,
      maxClients: nextMax,
      requireApproval: nextApproval,
      multiControllerCollab: nextCollab,
      resumeWindowSecs: nextResumeWindowSecs,
    }));
    onSetInputPolicy(
      nextMouse,
      nextKeyboard,
      nextMulti,
      nextMax,
      nextApproval,
      nextCollab,
      nextResumeWindowSecs
    );
  };

  const badgeClass = inSession
    ? "online"
    : online
      ? "online"
      : running
        ? "connecting"
        : "offline";
  const badgeText = inSession
    ? `${activeClients} 台已连接`
    : online
      ? "在线就绪"
      : running
        ? "连接中..."
        : "未开启共享";

  const onboardingStep = !canIssueInvites
    ? 1
    : activeInvites.length === 0 && activeSessions.length === 0
      ? 2
      : 3;

  const openIdentityModal = () => {
    setIdentityDraft({
      deviceId: draft.deviceId,
      password: draft.password,
    });
    setActiveModal("identity");
  };

  const openServerModal = () => {
    setServerDraft({
      serverUrl: draft.serverUrl,
      serverToken: draft.serverToken,
      certFingerprint: draft.certFingerprint,
      insecureTls: draft.insecureTls,
    });
    setActiveModal("server");
  };

  const closeModal = () => setActiveModal(null);

  const handleSaveIdentityModal = () => {
    const nextCfg: HostUiConfig = {
      ...draft,
      deviceId: identityDraft.deviceId.trim(),
      password: identityDraft.password.trim(),
    };
    setDraft(nextCfg);
    setDirty(running);
    onSaveOnly(nextCfg);
    closeModal();
  };

  const handleSaveServerModal = () => {
    const nextCfg: HostUiConfig = {
      ...draft,
      serverUrl: serverDraft.serverUrl.trim(),
      serverToken: serverDraft.serverToken.trim(),
      certFingerprint: serverDraft.certFingerprint.trim(),
      insecureTls: serverDraft.insecureTls,
    };
    setDraft(nextCfg);
    setDirty(running);
    onSaveOnly(nextCfg);
    closeModal();
  };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!draft.deviceId.trim() || draft.password.trim().length < 4) {
      openIdentityModal();
      return;
    }
    setDirty(false);
    onStartOrRestart(draft);
  };

  const handleGenPwdInModal = async () => {
    const next = await onGeneratePassword();
    if (next) {
      setIdentityDraft((prev) => ({ ...prev, password: next }));
      setShowPwd(true);
    }
  };

  const fillCloudPresetInModal = () => {
    if (!cloudPreset) return;
    setServerDraft({
      serverUrl: cloudPreset.serverUrl || serverDraft.serverUrl,
      serverToken: cloudPreset.serverToken ?? "",
      certFingerprint: cloudPreset.certFingerprint ?? "",
      insecureTls: Boolean(cloudPreset.insecureTls),
    });
  };

  const buildInvitePermissions = (): SessionPermissions =>
    inviteRole === "viewer"
      ? {
          ...VIEW_ONLY_PERMISSIONS,
          clipboard: inviteAllowClipboard,
          audio: inviteAllowAudio,
          fileTransfer: inviteAllowFiles,
        }
      : {
          ...STANDARD_CONTROL_PERMISSIONS,
          clipboard: inviteAllowClipboard,
          audio: inviteAllowAudio,
          fileTransfer: inviteAllowFiles,
        };

  const handleCreateInviteClick = () => {
    const perms = buildInvitePermissions();
    setAutoOpenLatestQr(true);
    onCreateInvite(
      inviteLabel.trim(),
      inviteRole,
      perms,
      inviteTtlSecs,
      inviteSingleUse
    );
    setInviteLabel("");
  };

  // File Scope Pickers (FILE-01)
  const currentSharedPaths = fileScope.sharedEntries.map((e) => e.path);

  const handlePickReceiveDir = async () => {
    const folder = await pickNativeFolder("选择接收远程上传文件的保存目录").catch(
      () => null
    );
    if (folder) {
      onUpdateFileScope(folder, currentSharedPaths);
    }
  };

  const handleAddSharedFolder = async () => {
    const folder = await pickNativeFolder("选择允许远程下载的共享文件夹").catch(
      () => null
    );
    if (folder) {
      onUpdateFileScope(fileScope.receiveDir, [...currentSharedPaths, folder]);
    }
  };

  const handleAddSharedFiles = async () => {
    const files = await pickNativeFiles("选择允许远程下载的单个或多个文件").catch(
      () => []
    );
    if (files.length > 0) {
      onUpdateFileScope(fileScope.receiveDir, [...currentSharedPaths, ...files]);
    }
  };

  const handleRemoveSharedPath = (targetPath: string) => {
    onUpdateFileScope(
      fileScope.receiveDir,
      currentSharedPaths.filter((p) => p !== targetPath)
    );
  };

  const visibleHistory = showAllHistory
    ? recentHistory
    : recentHistory.slice(0, 5);

  return (
    <form className="form-grid host-clean-layout" onSubmit={handleSubmit}>
      {/* ==================== 精简版三步引导条（UX-02） ==================== */}
      {showOnboarding && (
        <div className="onboarding-strip">
          <div className="onboarding-strip-steps">
            <span className={onboardingStep >= 1 ? "active" : ""}>1 开启共享</span>
            <span className="onboarding-arrow">→</span>
            <span className={onboardingStep >= 2 ? "active" : ""}>2 生成邀请</span>
            <span className="onboarding-arrow">→</span>
            <span className={onboardingStep >= 3 ? "active" : ""}>3 确认接入</span>
          </div>
          <button
            type="button"
            className="tb-btn"
            onClick={onDismissOnboarding}
          >
            跳过
          </button>
        </div>
      )}

      {/* ==================== 最高优先级：待确认请求（仅来访时显示，AUTH-01 & FILE-01） ==================== */}
      {pendingRequests.length > 0 && (
        <div className="approval-stack">
          {pendingRequests.map((req) => {
            const remSec = Math.max(
              0,
              Math.ceil((req.expiresAtMs - nowMs) / 1000)
            );
            const perms = getDraftPerms(req);
            const trustChecked = Boolean(trustOnApprove[req.sessionId]);
            const unattendedChecked = Boolean(
              unattendedOnApprove[req.sessionId]
            );
            const effectivePreviewRole: SessionRole =
              perms.mouse || perms.keyboard ? "controller" : "viewer";
            const naturalSummary = summarizePermissionsNatural(
              effectivePreviewRole,
              perms
            );
            return (
              <div
                key={req.sessionId}
                id={`approval-card-${req.sessionId}`}
                className={`approval-card ${focusApprovalSessionId === req.sessionId ? "focused" : ""}`}
              >
                <div className="approval-head">
                  <div className="approval-title-group">
                    <strong>🔔 新的连接请求：{req.clientName}</strong>
                    <span className="preset-badge warn">剩 {remSec}s</span>
                  </div>
                  <div className="approval-badges">
                    {req.authMethod === "invite" && (
                      <span className="preset-badge ok">
                        🎟 {req.inviteLabel || "临时邀请"}
                      </span>
                    )}
                    {req.authMethod === "trusted_device" && (
                      <span className="preset-badge ok">🔑 可信设备</span>
                    )}
                    <span className="preset-badge current">
                      {formatPlatformLabel(req.clientPlatform)}
                    </span>
                  </div>
                </div>

                {/* AUTH-05 #4: Natural-language summary of exact final permissions */}
                <div className="perm-summary-callout">
                  📋 <strong>权限摘要：</strong>
                  {naturalSummary}
                </div>

                <div className="approval-perms-grid">
                  <label className="perm-chip">
                    <input
                      type="checkbox"
                      checked={perms.mouse}
                      onChange={() => toggleDraftPerm(req, "mouse")}
                    />
                    鼠标
                  </label>
                  <label className="perm-chip">
                    <input
                      type="checkbox"
                      checked={perms.keyboard}
                      onChange={() => toggleDraftPerm(req, "keyboard")}
                    />
                    键盘
                  </label>
                  <label className="perm-chip">
                    <input
                      type="checkbox"
                      checked={perms.clipboard}
                      onChange={() => toggleDraftPerm(req, "clipboard")}
                    />
                    剪贴板
                  </label>
                  <label className="perm-chip">
                    <input
                      type="checkbox"
                      checked={perms.audio}
                      onChange={() => toggleDraftPerm(req, "audio")}
                    />
                    声音
                  </label>
                  <label className="perm-chip">
                    <input
                      type="checkbox"
                      checked={Boolean(perms.fileTransfer)}
                      onChange={() => toggleDraftPerm(req, "fileTransfer")}
                    />
                    📁 文件传输
                  </label>
                  <label className="perm-chip">
                    <input
                      type="checkbox"
                      checked={perms.admin}
                      onChange={() => toggleDraftPerm(req, "admin")}
                    />
                    管理员
                  </label>
                </div>

                {!req.trustedDeviceId && (
                  <div className="approval-trust-box">
                    <label className="host-check subtle-check">
                      <input
                        type="checkbox"
                        checked={trustChecked}
                        onChange={(e) => {
                          const checked = e.target.checked;
                          setTrustOnApprove((prev) => ({
                            ...prev,
                            [req.sessionId]: checked,
                          }));
                          if (!checked) {
                            setUnattendedOnApprove((prev) => ({
                              ...prev,
                              [req.sessionId]: false,
                            }));
                          }
                        }}
                      />
                      <span>
                        🔑 信任此设备（保存当前角色与权限绑定，不会自动升级权限）
                      </span>
                    </label>
                    {trustChecked && (
                      <label className="host-check subtle-check indent-check">
                        <input
                          type="checkbox"
                          checked={unattendedChecked}
                          onChange={(e) =>
                            setUnattendedOnApprove((prev) => ({
                              ...prev,
                              [req.sessionId]: e.target.checked,
                            }))
                          }
                        />
                        <span>
                          ⚡ 标记为「无人值守」设备（仅在关闭审批时按已勾选权限免确认接入）
                        </span>
                      </label>
                    )}
                  </div>
                )}

                <div className="approval-actions">
                  <button
                    type="button"
                    className="tb-btn danger-chip"
                    onClick={() => onRejectSession(req.sessionId)}
                  >
                    拒绝
                  </button>
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={() =>
                      onApproveSession(
                        req.sessionId,
                        "viewer",
                        {
                          ...VIEW_ONLY_PERMISSIONS,
                          clipboard: perms.clipboard,
                          audio: perms.audio,
                          fileTransfer: Boolean(perms.fileTransfer),
                        },
                        trustChecked,
                        false
                      )
                    }
                  >
                    👁 仅查看
                  </button>
                  <button
                    type="button"
                    className="tb-btn connect-chip"
                    onClick={() =>
                      onApproveSession(
                        req.sessionId,
                        "controller",
                        { ...perms, view: true },
                        trustChecked,
                        trustChecked && unattendedChecked
                      )
                    }
                  >
                    ✓ 允许控制
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* ==================== 常驻会中控制区（仅有人连接时显示，AUTH-03/04 & FILE-01） ==================== */}
      {activeSessions.length > 0 && (
        <div className={`live-session-card ${inputPaused ? "paused" : ""}`}>
          <div className="live-session-head">
            <div className="input-guard-title">
              <span className="host-dot online" />
              <strong>在线会话（{activeSessions.length} 台）</strong>
              {inputPaused && (
                <span className="preset-badge warn">输入已暂停</span>
              )}
            </div>
            <div className="live-session-top-actions">
              <button
                type="button"
                className={`tb-btn ${inputPaused ? "connect-chip" : ""}`}
                onClick={() => onSetInputPaused(!inputPaused)}
              >
                {inputPaused ? "▶ 恢复输入" : "⏸ 暂停输入"}
              </button>
              <button
                type="button"
                className="tb-btn danger-chip"
                onClick={onKickAllSessions}
                title="紧急停止快捷键 Ctrl+Alt+Shift+X"
              >
                🛑 结束全部
              </button>
            </div>
          </div>

          <div className="live-session-list">
            {activeSessions.map((sess) => {
              const isCtrl = sess.role === "controller";
              const fileAllowed = Boolean(sess.permissions.fileTransfer);
              return (
                <div key={sess.sessionId} className="live-session-row">
                  <div className="live-session-info">
                    <div className="live-session-name-row">
                      <strong>{sess.clientName}</strong>
                      <span
                        className={`preset-badge ${isCtrl ? "current" : "muted"}`}
                      >
                        {isCtrl ? "🎮 控制者" : "👁 仅查看"}
                      </span>
                      {fileAllowed && (
                        <span className="preset-badge ok">📁 文件</span>
                      )}
                      {sess.controlRequested && (
                        <span className="preset-badge warn">✋ 申请控制</span>
                      )}
                    </div>
                    <span className="update-meta">
                      {formatPlatformLabel(sess.clientPlatform)} ·{" "}
                      {summarizePermissions(sess.permissions)}
                    </span>
                  </div>

                  <div className="live-session-row-actions">
                    {sess.controlRequested ? (
                      <>
                        <button
                          type="button"
                          className="tb-btn connect-chip"
                          onClick={() =>
                            // AUTH-05 #3: Upgrading viewer to controller adds ONLY mouse + keyboard, preserving existing data perms!
                            onUpdateSessionPermissions(
                              sess.sessionId,
                              "controller",
                              upgradePermissionsToController(sess.permissions)
                            )
                          }
                        >
                          同意控制
                        </button>
                        <button
                          type="button"
                          className="tb-btn"
                          onClick={() => onDenyControlRequest(sess.sessionId)}
                        >
                          忽略
                        </button>
                      </>
                    ) : (
                      <button
                        type="button"
                        className={`tb-btn ${isCtrl ? "" : "connect-chip"}`}
                        onClick={() =>
                          onUpdateSessionPermissions(
                            sess.sessionId,
                            isCtrl ? "viewer" : "controller",
                            isCtrl
                              ? {
                                  ...sess.permissions,
                                  view: true,
                                  mouse: false,
                                  keyboard: false,
                                  admin: false,
                                }
                              : upgradePermissionsToController(sess.permissions)
                          )
                        }
                      >
                        {isCtrl ? "改仅查看" : "设控制者"}
                      </button>
                    )}
                    <button
                      type="button"
                      className={`tb-btn ${fileAllowed ? "active" : ""}`}
                      onClick={() =>
                        onUpdateSessionPermissions(sess.sessionId, sess.role, {
                          ...sess.permissions,
                          fileTransfer: !fileAllowed,
                        })
                      }
                      title="实时开启或关闭该会话的文件传输权限"
                    >
                      {fileAllowed ? "📁 关文件" : "📁 允文件"}
                    </button>
                    {!sess.trustedDeviceId && (
                      <button
                        type="button"
                        className="tb-btn"
                        onClick={() => onTrustActiveSession(sess.sessionId)}
                      >
                        🔑 信任
                      </button>
                    )}
                    <button
                      type="button"
                      className="tb-btn danger-text"
                      onClick={() => onKickSession(sess.sessionId)}
                    >
                      断开
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
          <div className="update-meta">
            全局紧急停止：<strong>Ctrl + Alt + Shift + X</strong>
          </div>
        </div>
      )}

      {/* ==================== 1. 紧凑型本机状态主卡 ==================== */}
      <div className={`host-hero-card compact ${badgeClass}`}>
        <div className="host-hero-top">
          <div className="host-hero-info">
            <div className="fold-title-group">
              <span className={`host-dot ${badgeClass}`} />
              <strong>{badgeText}</strong>
              {status?.elevatedServiceRunning && !running && (
                <span className="preset-badge ok">系统服务运行中</span>
              )}
              {anyInputBlocked && (
                <span className="preset-badge warn">鼠键受限</span>
              )}
            </div>
            <div className="host-id-line">
              <span className="modal-trigger-sub">
                设备 ID：<code>{effectiveDeviceId || "未设置"}</code>
              </span>
              {effectiveDeviceId && (
                <button
                  type="button"
                  className="inline-link-btn"
                  onClick={() => onCopyText(effectiveDeviceId, "本机设备 ID")}
                >
                  复制
                </button>
              )}
            </div>
          </div>

          <div className="host-hero-actions">
            {dirty && running && (
              <button
                type="submit"
                className="tb-btn"
                disabled={busy}
              >
                应用重启
              </button>
            )}
            {running ? (
              <button
                type="button"
                className="tb-btn danger-chip"
                disabled={busy}
                onClick={onStop}
              >
                停止共享
              </button>
            ) : (
              <button
                type="submit"
                className="tb-btn connect-chip"
                disabled={busy || !binFound}
              >
                {busy ? "启动中..." : "开启共享本机"}
              </button>
            )}
          </div>
        </div>

        {!binFound && (
          <div className="status-banner error">
            未找到内置的 litedesk-host.exe 组件，请重新安装最新版 LiteDesk。
          </div>
        )}
      </div>

      {/* ==================== 2. 简洁三分栏工作区（消除长页面堆叠） ==================== */}
      <div className="host-subtabs" role="tablist">
        <button
          type="button"
          role="tab"
          aria-selected={subTab === "share"}
          className={`host-subtab ${subTab === "share" ? "active" : ""}`}
          onClick={() => setSubTab("share")}
        >
          🎟 邀请共享
          {activeInvites.length > 0 && (
            <span className="subtab-count">{activeInvites.length}</span>
          )}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={subTab === "devices"}
          className={`host-subtab ${subTab === "devices" ? "active" : ""}`}
          onClick={() => setSubTab("devices")}
        >
          🗂️ 设备与记录
          {trustedDevices.length > 0 && (
            <span className="subtab-count">{trustedDevices.length}</span>
          )}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={subTab === "settings"}
          className={`host-subtab ${subTab === "settings" ? "active" : ""}`}
          onClick={() => setSubTab("settings")}
        >
          ⚙️ 共享设置
        </button>
      </div>

      {/* ==================== Tab 1：邀请共享（清爽首屏） ==================== */}
      {subTab === "share" && (
        <div className="host-tab-body">
          <div className="invite-card clean">
            <div className="invite-clean-head">
              <div>
                <strong>生成临时邀请</strong>
                <span className="update-meta">
                  对方扫码或粘贴链接即可发起接入，不含长期密码
                </span>
              </div>
              <button
                type="button"
                className="tb-btn connect-chip"
                disabled={!canIssueInvites || busy}
                title={
                  canIssueInvites
                    ? "生成临时邀请二维码与链接"
                    : "请先开启共享本机"
                }
                onClick={handleCreateInviteClick}
              >
                + 生成二维码
              </button>
            </div>

            <div className="invite-controls-compact">
              <div className="tb-segmented">
                <button
                  type="button"
                  className={`tb-seg-btn ${inviteRole === "controller" ? "active" : ""}`}
                  onClick={() => setInviteRole("controller")}
                >
                  🎮 允许控制
                </button>
                <button
                  type="button"
                  className={`tb-seg-btn ${inviteRole === "viewer" ? "active" : ""}`}
                  onClick={() => setInviteRole("viewer")}
                >
                  👁 仅查看
                </button>
              </div>

              <div className="tb-segmented">
                {[
                  { secs: 600, label: "10分" },
                  { secs: 1800, label: "30分" },
                  { secs: 7200, label: "2小时" },
                ].map((opt) => (
                  <button
                    key={opt.secs}
                    type="button"
                    className={`tb-seg-btn ${inviteTtlSecs === opt.secs ? "active" : ""}`}
                    onClick={() => setInviteTtlSecs(opt.secs)}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
            </div>

            <div className="invite-options-compact">
              <input
                type="text"
                className="invite-note-input"
                value={inviteLabel}
                onChange={(e) => setInviteLabel(e.target.value)}
                placeholder="备注（可选，如：临时排查）"
                maxLength={28}
              />
              <label className="perm-chip">
                <input
                  type="checkbox"
                  checked={inviteSingleUse}
                  onChange={(e) => setInviteSingleUse(e.target.checked)}
                />
                单次
              </label>
              <label className="perm-chip" title="AUTH-05：默认关闭，勾选才附带剪贴板权限">
                <input
                  type="checkbox"
                  checked={inviteAllowClipboard}
                  onChange={(e) => setInviteAllowClipboard(e.target.checked)}
                />
                剪贴板
              </label>
              <label className="perm-chip" title="AUTH-05：默认关闭，勾选才附带声音权限">
                <input
                  type="checkbox"
                  checked={inviteAllowAudio}
                  onChange={(e) => setInviteAllowAudio(e.target.checked)}
                />
                声音
              </label>
              <label className="perm-chip" title="AUTH-05：默认关闭，勾选才附带文件传输权限">
                <input
                  type="checkbox"
                  checked={inviteAllowFiles}
                  onChange={(e) => setInviteAllowFiles(e.target.checked)}
                />
                📁 文件
              </label>
            </div>

            <div className="perm-summary-callout subtle">
              {summarizePermissionsNatural(inviteRole, buildInvitePermissions())}
            </div>

            {!canIssueInvites && (
              <div className="update-meta">
                请先点击上方「开启共享本机」，随后即可生成限时、可随时撤销的邀请。
              </div>
            )}

            {activeInvites.length > 0 && (
              <div className="invite-list">
                {activeInvites.map((inv) => (
                  <div key={inv.inviteId} className="invite-item-row">
                    <div className="live-session-info">
                      <div className="live-session-name-row">
                        <strong>{inv.label}</strong>
                        <span className="preset-badge current">
                          {inv.role === "viewer" ? "仅查看" : "允许控制"}
                        </span>
                        {inv.permissions.fileTransfer && (
                          <span className="preset-badge ok">📁 文件</span>
                        )}
                        <span className="preset-badge warn">
                          剩 {formatRemaining(inv.expiresAtMs, nowMs)}
                        </span>
                      </div>
                    </div>
                    <div className="live-session-row-actions">
                      <button
                        type="button"
                        className="tb-btn"
                        onClick={() => {
                          setSelectedQrInviteId(inv.inviteId);
                          setActiveModal("qr");
                        }}
                      >
                        二维码
                      </button>
                      <button
                        type="button"
                        className="tb-btn connect-chip"
                        onClick={() =>
                          onCopyText(makeInviteUri(inv), `临时邀请（${inv.label}）`)
                        }
                      >
                        复制
                      </button>
                      <button
                        type="button"
                        className="tb-btn danger-text"
                        onClick={() => onRevokeInvite(inv.inviteId)}
                      >
                        撤销
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* 底部一行式安全摘要（点击直达共享设置） */}
          <div className="host-summary-bar">
            <div className="host-summary-pills">
              <span className={`preset-badge ${requireApproval ? "ok" : "muted"}`}>
                {requireApproval ? "🔐 需本机确认" : "⚡ 免审批"}
              </span>
              <span className={`preset-badge ${anyInputBlocked ? "warn" : "muted"}`}>
                {anyInputBlocked ? "🚫 鼠键受限" : "🖱️ 鼠键正常"}
              </span>
              <span className="preset-badge muted">
                📁 共享 {fileScope.sharedEntries.length} 项
              </span>
            </div>
            <button
              type="button"
              className="inline-link-btn"
              onClick={() => setSubTab("settings")}
            >
              调整安全与文件范围 ▸
            </button>
          </div>
        </div>
      )}

      {/* ==================== Tab 2：可信设备 + 最近访问记录（PRIV-04 & HIST-01） ==================== */}
      {subTab === "devices" && (
        <div className="host-tab-body">
          <div className="trusted-card clean">
            <div className="input-guard-head">
              <strong>🔑 可信设备（{trustedDevices.length}）</strong>
            </div>
            {trustedDevices.length === 0 ? (
              <div className="update-meta">
                暂无可信设备。同意来访请求时勾选「信任此设备」，下次可免输密码接入，随时可在此改名或移除。
              </div>
            ) : (
              <div className="invite-list">
                {trustedDevices.map((dev) => {
                  const isRenaming = renamingId === dev.deviceKeyId;
                  const isEditingPolicy =
                    editingPolicyId === dev.deviceKeyId && policyDraft !== null;
                  const devRole: SessionRole = dev.allowedRole ?? "viewer";
                  const devPerms: SessionPermissions =
                    dev.allowedPermissions ?? VIEW_ONLY_PERMISSIONS;
                  const devUnattended = Boolean(dev.unattendedAllowed);
                  return (
                    <div
                      key={dev.deviceKeyId}
                      className="invite-item-row trusted-device-card"
                    >
                      <div className="trusted-device-top">
                        <div className="live-session-info">
                          {isRenaming ? (
                            <div className="input-with-actions">
                              <input
                                type="text"
                                value={renameDraft}
                                onChange={(e) => setRenameDraft(e.target.value)}
                                maxLength={40}
                                autoFocus
                              />
                              <button
                                type="button"
                                className="tb-btn connect-chip"
                                onClick={() => {
                                  if (renameDraft.trim()) {
                                    onRenameTrustedDevice(
                                      dev.deviceKeyId,
                                      renameDraft.trim()
                                    );
                                  }
                                  setRenamingId(null);
                                }}
                              >
                                保存
                              </button>
                              <button
                                type="button"
                                className="tb-btn"
                                onClick={() => setRenamingId(null)}
                              >
                                取消
                              </button>
                            </div>
                          ) : (
                            <>
                              <div className="live-session-name-row">
                                <strong>{dev.name}</strong>
                                <span
                                  className={`preset-badge ${devRole === "controller" ? "current" : "muted"}`}
                                >
                                  {devRole === "controller"
                                    ? "🎮 允许控制"
                                    : "👁 仅查看"}
                                </span>
                                {devUnattended && (
                                  <span className="preset-badge warn">
                                    ⚡ 无人值守
                                  </span>
                                )}
                                <span className="preset-badge muted">
                                  {formatPlatformLabel(dev.clientPlatform)}
                                </span>
                              </div>
                              <span className="update-meta">
                                绑定权限：
                                {summarizePermissionsCompact(devRole, devPerms)} ·
                                最近使用：{formatTimeShort(dev.lastUsedAtMs)}
                              </span>
                            </>
                          )}
                        </div>
                        {!isRenaming && (
                          <div className="live-session-row-actions">
                            <button
                              type="button"
                              className={`tb-btn ${isEditingPolicy ? "active" : ""}`}
                              onClick={() => {
                                if (isEditingPolicy) {
                                  setEditingPolicyId(null);
                                  setPolicyDraft(null);
                                } else {
                                  setRenamingId(null);
                                  setEditingPolicyId(dev.deviceKeyId);
                                  setPolicyDraft({
                                    role: devRole,
                                    permissions: { ...devPerms, view: true },
                                    unattendedAllowed: devUnattended,
                                  });
                                }
                              }}
                            >
                              {isEditingPolicy ? "收起" : "权限"}
                            </button>
                            <button
                              type="button"
                              className="tb-btn"
                              onClick={() => {
                                setEditingPolicyId(null);
                                setPolicyDraft(null);
                                setRenamingId(dev.deviceKeyId);
                                setRenameDraft(dev.name);
                              }}
                            >
                              改名
                            </button>
                            <button
                              type="button"
                              className="tb-btn danger-text"
                              onClick={() =>
                                onRemoveTrustedDevice(dev.deviceKeyId)
                              }
                            >
                              移除
                            </button>
                          </div>
                        )}
                      </div>

                      {isEditingPolicy && policyDraft && (
                        <div className="trusted-policy-editor">
                          <div className="tb-segmented">
                            <button
                              type="button"
                              className={`tb-seg-btn ${policyDraft.role === "viewer" ? "active" : ""}`}
                              onClick={() =>
                                setPolicyDraft((prev) =>
                                  prev
                                    ? {
                                        role: "viewer",
                                        permissions: {
                                          ...prev.permissions,
                                          view: true,
                                          mouse: false,
                                          keyboard: false,
                                          admin: false,
                                        },
                                        unattendedAllowed: false,
                                      }
                                    : null
                                )
                              }
                            >
                              👁 仅查看
                            </button>
                            <button
                              type="button"
                              className={`tb-seg-btn ${policyDraft.role === "controller" ? "active" : ""}`}
                              onClick={() =>
                                setPolicyDraft((prev) =>
                                  prev
                                    ? {
                                        ...prev,
                                        role: "controller",
                                        permissions: upgradePermissionsToController(
                                          prev.permissions
                                        ),
                                      }
                                    : null
                                )
                              }
                            >
                              🎮 允许控制
                            </button>
                          </div>

                          <div className="approval-perms-grid">
                            <label className="perm-chip">
                              <input
                                type="checkbox"
                                disabled={policyDraft.role === "viewer"}
                                checked={
                                  policyDraft.role === "controller" &&
                                  policyDraft.permissions.mouse
                                }
                                onChange={(e) =>
                                  setPolicyDraft((prev) =>
                                    prev
                                      ? {
                                          ...prev,
                                          permissions: {
                                            ...prev.permissions,
                                            mouse: e.target.checked,
                                          },
                                        }
                                      : null
                                  )
                                }
                              />
                              鼠标
                            </label>
                            <label className="perm-chip">
                              <input
                                type="checkbox"
                                disabled={policyDraft.role === "viewer"}
                                checked={
                                  policyDraft.role === "controller" &&
                                  policyDraft.permissions.keyboard
                                }
                                onChange={(e) =>
                                  setPolicyDraft((prev) =>
                                    prev
                                      ? {
                                          ...prev,
                                          permissions: {
                                            ...prev.permissions,
                                            keyboard: e.target.checked,
                                          },
                                        }
                                      : null
                                  )
                                }
                              />
                              键盘
                            </label>
                            <label className="perm-chip">
                              <input
                                type="checkbox"
                                checked={policyDraft.permissions.clipboard}
                                onChange={(e) =>
                                  setPolicyDraft((prev) =>
                                    prev
                                      ? {
                                          ...prev,
                                          permissions: {
                                            ...prev.permissions,
                                            clipboard: e.target.checked,
                                          },
                                        }
                                      : null
                                  )
                                }
                              />
                              剪贴板
                            </label>
                            <label className="perm-chip">
                              <input
                                type="checkbox"
                                checked={policyDraft.permissions.audio}
                                onChange={(e) =>
                                  setPolicyDraft((prev) =>
                                    prev
                                      ? {
                                          ...prev,
                                          permissions: {
                                            ...prev.permissions,
                                            audio: e.target.checked,
                                          },
                                        }
                                      : null
                                  )
                                }
                              />
                              声音
                            </label>
                            <label className="perm-chip">
                              <input
                                type="checkbox"
                                checked={Boolean(
                                  policyDraft.permissions.fileTransfer
                                )}
                                onChange={(e) =>
                                  setPolicyDraft((prev) =>
                                    prev
                                      ? {
                                          ...prev,
                                          permissions: {
                                            ...prev.permissions,
                                            fileTransfer: e.target.checked,
                                          },
                                        }
                                      : null
                                  )
                                }
                              />
                              📁 文件
                            </label>
                            <label className="perm-chip">
                              <input
                                type="checkbox"
                                disabled={policyDraft.role === "viewer"}
                                checked={
                                  policyDraft.role === "controller" &&
                                  policyDraft.permissions.admin
                                }
                                onChange={(e) =>
                                  setPolicyDraft((prev) =>
                                    prev
                                      ? {
                                          ...prev,
                                          permissions: {
                                            ...prev.permissions,
                                            admin: e.target.checked,
                                          },
                                        }
                                      : null
                                  )
                                }
                              />
                              管理员
                            </label>
                          </div>

                          <label className="host-check subtle-check">
                            <input
                              type="checkbox"
                              disabled={policyDraft.role === "viewer"}
                              checked={
                                policyDraft.role === "controller" &&
                                policyDraft.unattendedAllowed
                              }
                              onChange={(e) =>
                                setPolicyDraft((prev) =>
                                  prev
                                    ? {
                                        ...prev,
                                        unattendedAllowed: e.target.checked,
                                      }
                                    : null
                                )
                              }
                            />
                            <span>
                              ⚡ 标记为「无人值守」设备（关闭审批时允许使用完整已勾选权限，含管理员操作）
                            </span>
                          </label>

                          <div className="perm-summary-callout subtle">
                            {summarizePermissionsNatural(
                              policyDraft.role,
                              policyDraft.permissions
                            )}
                          </div>

                          <div className="live-session-row-actions">
                            <button
                              type="button"
                              className="tb-btn connect-chip"
                              onClick={() => {
                                onUpdateTrustedDevicePolicy(
                                  dev.deviceKeyId,
                                  policyDraft.role,
                                  { ...policyDraft.permissions, view: true },
                                  policyDraft.role === "controller" &&
                                    policyDraft.unattendedAllowed
                                );
                                setEditingPolicyId(null);
                                setPolicyDraft(null);
                              }}
                            >
                              保存权限边界
                            </button>
                            <button
                              type="button"
                              className="tb-btn"
                              onClick={() => {
                                setEditingPolicyId(null);
                                setPolicyDraft(null);
                              }}
                            >
                              取消
                            </button>
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>

          {/* HIST-01：本机最近被控会话记录 */}
          <div className="trusted-card clean">
            <div className="input-guard-head">
              <strong>🕒 最近被控记录（{recentHistory.length}）</strong>
              {recentHistory.length > 0 && (
                <button
                  type="button"
                  className="tb-btn danger-text"
                  onClick={onClearSessionHistory}
                >
                  清空记录
                </button>
              )}
            </div>

            {recentHistory.length === 0 ? (
              <div className="update-meta">
                暂无会话记录。本机仅保存访问对象、时间、权限与结束原因，绝不保存画面、声音、剪贴板、文件内容或密码。
              </div>
            ) : (
              <div className="history-list">
                {visibleHistory.map((item) => {
                  const badge = formatHistoryOutcome(item.outcome);
                  const expanded = expandedHistoryId === item.id;
                  return (
                    <div
                      key={item.id}
                      className={`history-row ${expanded ? "expanded" : ""}`}
                    >
                      <button
                        type="button"
                        className="history-row-summary"
                        onClick={() =>
                          setExpandedHistoryId(expanded ? null : item.id)
                        }
                      >
                        <div className="history-row-main">
                          <strong>{item.peerName}</strong>
                          <span className={`preset-badge ${badge.tone}`}>
                            {badge.label}
                          </span>
                        </div>
                        <div className="history-row-meta">
                          <span>{formatHistoryTime(item.startedAtMs)}</span>
                          <span>·</span>
                          <span>{formatHistoryDuration(item.durationSecs)}</span>
                          <span>{expanded ? "▴" : "▾"}</span>
                        </div>
                      </button>
                      {expanded && (
                        <div className="history-row-detail">
                          <div>
                            来源：{formatPlatformLabel(item.peerPlatform)} · 方式：
                            {formatHistoryAuthMethod(item.authMethod)} · 角色：
                            {item.role === "controller" ? "控制者" : "仅查看"}
                          </div>
                          <div>
                            本次权限：{formatHistoryPermissions(item.permissions)}
                          </div>
                          {item.failureReason && (
                            <div className="history-reason">
                              原因：{item.failureReason}
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })}

                {recentHistory.length > 5 && (
                  <button
                    type="button"
                    className="inline-link-btn"
                    onClick={() => setShowAllHistory((v) => !v)}
                  >
                    {showAllHistory
                      ? "收起记录"
                      : `展开全部 ${recentHistory.length} 条记录 ▾`}
                  </button>
                )}
              </div>
            )}
          </div>
        </div>
      )}

      {/* ==================== Tab 3：共享设置（分组清爽管理） ==================== */}
      {subTab === "settings" && (
        <div className="host-tab-body">
          {/* 组 1：授权与鼠键保护 */}
          <div className={`input-guard-card clean ${anyInputBlocked ? "locked" : ""}`}>
            <div className="input-guard-head">
              <strong>🛡️ 访问策略与输入保护</strong>
              <button
                type="button"
                className={`tb-btn ${anyInputBlocked ? "connect-chip" : "danger-text"}`}
                disabled={busy}
                onClick={() =>
                  handleToggleInputPolicy(!anyInputBlocked, !anyInputBlocked)
                }
              >
                {anyInputBlocked ? "🔓 恢复鼠键" : "🚫 一键禁鼠键"}
              </button>
            </div>

            <div className="settings-toggle-list">
              <label className="host-check">
                <input
                  type="checkbox"
                  checked={requireApproval}
                  disabled={busy}
                  onChange={(e) => {
                    const nextVal = e.target.checked;
                    // AUTH-06 #4: Switching from approval-required -> unattended MUST list affected trusted devices and require confirmation.
                    if (requireApproval && !nextVal) {
                      setActiveModal("unattended_confirm");
                      return;
                    }
                    handleToggleInputPolicy(
                      mouseDisabled,
                      keyboardDisabled,
                      allowMultiClient,
                      maxClients,
                      nextVal,
                      multiControllerCollab,
                      resumeWindowSecs
                    );
                  }}
                />
                <span>🔐 连接前需本机弹窗确认（同意前不传输画面）</span>
              </label>

              {/* RL-04 #2: Configurable short-lived recovery window (1-5 min, default 4 min) */}
              <div className="input-guard-multi-row">
                <span className="update-meta" style={{ color: "#e2e8f0" }}>
                  🔄 断线自动恢复窗口（无需重复审批）
                </span>
                <div className="multi-max-pills">
                  {[
                    { secs: 120, label: "2分钟" },
                    { secs: 240, label: "4分钟" },
                    { secs: 300, label: "5分钟" },
                  ].map((opt) => (
                    <button
                      key={opt.secs}
                      type="button"
                      className={`tb-seg-btn ${resumeWindowSecs === opt.secs ? "active" : ""}`}
                      disabled={busy}
                      onClick={() => {
                        if (resumeWindowSecs === opt.secs) return;
                        handleToggleInputPolicy(
                          mouseDisabled,
                          keyboardDisabled,
                          allowMultiClient,
                          maxClients,
                          requireApproval,
                          multiControllerCollab,
                          opt.secs
                        );
                      }}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="input-guard-toggles">
                <button
                  type="button"
                  className={`guard-toggle-btn ${mouseDisabled ? "blocked" : ""}`}
                  disabled={busy}
                  onClick={() =>
                    handleToggleInputPolicy(!mouseDisabled, keyboardDisabled)
                  }
                >
                  {mouseDisabled ? "🚫 鼠标已禁（点此解除）" : "🖱️ 禁用远程鼠标"}
                </button>
                <button
                  type="button"
                  className={`guard-toggle-btn ${keyboardDisabled ? "blocked" : ""}`}
                  disabled={busy}
                  onClick={() =>
                    handleToggleInputPolicy(mouseDisabled, !keyboardDisabled)
                  }
                >
                  {keyboardDisabled ? "🚫 键盘已禁（点此解除）" : "⌨️ 禁用远程键盘"}
                </button>
              </div>

              <div className="input-guard-multi-row">
                <label className="host-check">
                  <input
                    type="checkbox"
                    checked={allowMultiClient}
                    disabled={busy}
                    onChange={(e) =>
                      handleToggleInputPolicy(
                        mouseDisabled,
                        keyboardDisabled,
                        e.target.checked,
                        maxClients
                      )
                    }
                  />
                  <span>👥 允许多端连接（默认 1 控制者 + 多人查看）</span>
                </label>
                {allowMultiClient && (
                  <div className="multi-max-pills">
                    {[2, 4, 6, 8].map((n) => (
                      <button
                        key={n}
                        type="button"
                        className={`tb-seg-btn ${maxClients === n ? "active" : ""}`}
                        disabled={busy}
                        onClick={() => {
                          if (maxClients === n) return;
                          handleToggleInputPolicy(
                            mouseDisabled,
                            keyboardDisabled,
                            true,
                            n
                          );
                        }}
                      >
                        {n}台
                      </button>
                    ))}
                  </div>
                )}
              </div>

              {allowMultiClient && (
                <label className="host-check subtle-check">
                  <input
                    type="checkbox"
                    checked={multiControllerCollab}
                    disabled={busy}
                    onChange={(e) =>
                      handleToggleInputPolicy(
                        mouseDisabled,
                        keyboardDisabled,
                        allowMultiClient,
                        maxClients,
                        requireApproval,
                        e.target.checked
                      )
                    }
                  />
                  <span>高级：允许多台设备同时操控鼠键</span>
                </label>
              )}
            </div>
          </div>

          {/* 组 2：安全文件传输范围（FILE-01 #1：默认不开放整盘浏览） */}
          <div className="trusted-card clean">
            <div className="input-guard-head">
              <strong>📁 文件传输范围（默认不开放整盘浏览）</strong>
            </div>

            <div className="file-scope-row">
              <div className="file-scope-info">
                <span className="file-scope-label">接收对方上传文件的目录</span>
                <code className="file-scope-path">
                  {fileScope.receiveDir || "未设置"}
                </code>
              </div>
              <div className="live-session-row-actions">
                <button
                  type="button"
                  className="tb-btn"
                  onClick={() => void handlePickReceiveDir()}
                >
                  更改
                </button>
                <button
                  type="button"
                  className="tb-btn"
                  onClick={() => void openLocalFolder(fileScope.receiveDir)}
                >
                  打开
                </button>
              </div>
            </div>

            <div className="file-scope-section">
              <div className="input-guard-head">
                <span className="file-scope-label">
                  允许对方下载的共享文件/文件夹（{fileScope.sharedEntries.length}）
                </span>
                <div className="live-session-row-actions">
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={() => void handleAddSharedFiles()}
                  >
                    + 添加文件
                  </button>
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={() => void handleAddSharedFolder()}
                  >
                    + 添加文件夹
                  </button>
                </div>
              </div>

              {fileScope.sharedEntries.length === 0 ? (
                <div className="update-meta">
                  暂未添加共享项。仅当您在上方明确添加文件或文件夹，且为会话勾选「文件传输」权限后，对方才能下载这些项目。
                </div>
              ) : (
                <div className="invite-list">
                  {fileScope.sharedEntries.map((entry) => (
                    <div key={entry.entryId} className="invite-item-row">
                      <div className="live-session-info">
                        <div className="live-session-name-row">
                          <strong>
                            {entry.isDir ? "📂" : "📄"} {entry.label}
                          </strong>
                        </div>
                        <span className="update-meta file-scope-path">
                          {entry.path}
                        </span>
                      </div>
                      <button
                        type="button"
                        className="tb-btn danger-text"
                        onClick={() => handleRemoveSharedPath(entry.path)}
                      >
                        移除
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>

          {/* 组 3：运行选项与二级凭据/网络入口 */}
          <div className="trusted-card clean">
            <div className="host-options-grid">
              <label className="host-check">
                <input
                  type="checkbox"
                  checked={draft.autoStart}
                  onChange={(e) => update("autoStart", e.target.checked)}
                />
                <span>打开软件自动开启共享</span>
              </label>
              <label className="host-check">
                <input
                  type="checkbox"
                  checked={draft.keepRunningOnExit}
                  onChange={(e) => update("keepRunningOnExit", e.target.checked)}
                />
                <span>关闭窗口保持后台运行</span>
              </label>
            </div>

            <div className="checkbox-row">
              <button type="button" className="tb-btn" onClick={openIdentityModal}>
                🆔 设备 ID 与长期密码 ▸
              </button>
              <button type="button" className="tb-btn" onClick={openServerModal}>
                🌐 网络与信令 ▸
              </button>
              <button
                type="button"
                className="tb-btn"
                onClick={() => setActiveModal("logs")}
              >
                📜 日志 ({status?.recentLogs.length ?? 0})
              </button>
            </div>
          </div>
        </div>
      )}

      {errorText && <div className="status-banner error">{errorText}</div>}

      {/* ==================== 弹窗 Q：临时邀请二维码与分享（PRIV-03） ==================== */}
      {activeModal === "qr" && selectedQrInvite && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>📱 临时邀请二维码（{selectedQrInvite.label}）</strong>
              <span className="preset-badge warn">
                剩 {formatRemaining(selectedQrInvite.expiresAtMs, nowMs)}
              </span>
            </div>

            <div className="modal-body">
              <div className="qr-modal-content">
                <div className="qr-svg-frame">
                  {qrSvgHtml ? (
                    <div
                      className="qr-svg-box"
                      dangerouslySetInnerHTML={{ __html: qrSvgHtml }}
                    />
                  ) : (
                    <div className="update-meta">正在生成二维码...</div>
                  )}
                </div>

                <div className="qr-meta-badges">
                  <span className="preset-badge current">
                    {selectedQrInvite.role === "viewer"
                      ? "👁 仅查看"
                      : "🎮 允许控制"}
                  </span>
                  {selectedQrInvite.permissions.fileTransfer && (
                    <span className="preset-badge ok">📁 含文件权限</span>
                  )}
                  <span className="preset-badge muted">
                    {selectedQrInvite.singleUse ? "单次有效" : "多次有效"}
                  </span>
                  <span className="preset-badge ok">不含长期密码</span>
                </div>

                <div className="perm-summary-callout subtle" style={{ width: "100%" }}>
                  {summarizePermissionsNatural(
                    selectedQrInvite.role,
                    selectedQrInvite.permissions
                  )}
                </div>

                <div className="qr-link-preview">
                  <code>{makeInviteUri(selectedQrInvite)}</code>
                </div>

                <div className="update-meta" style={{ textAlign: "center" }}>
                  手机端扫码或电脑端粘贴链接即可接入；若已开启连接前确认，接入时仍需本机同意。
                </div>
              </div>
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn-secondary danger-text"
                onClick={() => {
                  onRevokeInvite(selectedQrInvite.inviteId);
                  closeModal();
                }}
              >
                撤销邀请
              </button>
              <button
                type="button"
                className="btn-secondary"
                onClick={() =>
                  onCopyText(
                    makeInviteUri(selectedQrInvite),
                    `临时邀请（${selectedQrInvite.label}）`
                  )
                }
              >
                📋 复制链接
              </button>
              <button
                type="button"
                className="btn-primary modal-save-btn"
                onClick={closeModal}
              >
                完成
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 U：切换免审批确认（AUTH-06 #4） ==================== */}
      {activeModal === "unattended_confirm" && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal-dialog wide" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>⚠️ 确认关闭「连接前需本机确认」？</strong>
            </div>

            <div className="modal-body">
              <div className="form-grid">
                <div className="status-banner">
                  关闭审批后，已知可信设备与持有长期密码的设备将无需您点击确认即可直接接入。可信设备将严格按各自绑定的角色和权限生效（仅查看设备不会自动升级为鼠键控制）。
                </div>

                <div className="field">
                  <label>
                    将受免审批模式影响的可信设备（{trustedDevices.length} 台）
                  </label>
                  {trustedDevices.length === 0 ? (
                    <div className="update-meta">
                      当前暂无已保存的可信设备；但持有本机长期访问密码的设备将可直接免审批接入。
                    </div>
                  ) : (
                    <div className="unattended-device-list">
                      {trustedDevices.map((dev) => {
                        const r: SessionRole = dev.allowedRole ?? "viewer";
                        const p: SessionPermissions =
                          dev.allowedPermissions ?? VIEW_ONLY_PERMISSIONS;
                        const unatt = Boolean(dev.unattendedAllowed);
                        return (
                          <div
                            key={dev.deviceKeyId}
                            className="unattended-device-item"
                          >
                            <div className="live-session-name-row">
                              <strong>{dev.name}</strong>
                              <span
                                className={`preset-badge ${r === "controller" ? "current" : "muted"}`}
                              >
                                {r === "controller" ? "🎮 控制者" : "👁 仅查看"}
                              </span>
                              <span
                                className={`preset-badge ${unatt ? "warn" : "ok"}`}
                              >
                                {unatt
                                  ? "⚡ 无人值守（含已授管理员权限）"
                                  : r === "viewer"
                                    ? "🔒 仅查看，不可操作鼠键"
                                    : "🔒 仅绑定权限，不含管理员"}
                              </span>
                            </div>
                            <span className="update-meta">
                              {summarizePermissionsNatural(r, {
                                ...p,
                                admin: unatt ? p.admin : false,
                              })}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              </div>
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn-secondary"
                onClick={closeModal}
              >
                取消，保持需审批
              </button>
              <button
                type="button"
                className="btn-primary modal-save-btn"
                onClick={() => {
                  handleToggleInputPolicy(
                    mouseDisabled,
                    keyboardDisabled,
                    allowMultiClient,
                    maxClients,
                    false,
                    multiControllerCollab,
                    resumeWindowSecs
                  );
                  closeModal();
                }}
              >
                确认切换为免审批
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 A：设备 ID 与长期密码 ==================== */}
      {activeModal === "identity" && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>🆔 本机设备 ID 与长期访问密码</strong>
            </div>

            <div className="modal-body">
              <div className="form-grid">
                <div className="status-banner">
                  💡 日常协作推荐优先使用「临时邀请」；长期密码适合个人无人值守设备。
                </div>

                {status?.elevatedServiceRunning && (
                  <div className="status-banner">
                    🛡️ 检测到系统服务（LiteDeskService）正在运行。如需另开实例，请使用不同设备 ID。
                  </div>
                )}

                <div className="field">
                  <label>本机设备 ID</label>
                  <div className="input-with-actions">
                    <input
                      type="text"
                      value={identityDraft.deviceId}
                      onChange={(e) =>
                        setIdentityDraft((prev) => ({
                          ...prev,
                          deviceId: e.target.value,
                        }))
                      }
                      placeholder="例如 pc-office-01"
                    />
                    <button
                      type="button"
                      className="tb-btn"
                      onClick={() =>
                        onCopyText(identityDraft.deviceId, "本机设备 ID")
                      }
                    >
                      复制
                    </button>
                  </div>
                </div>

                <div className="field">
                  <label>长期访问密码（4~64 位，本地 Argon2id 哈希）</label>
                  <div className="input-with-actions">
                    <input
                      type={showPwd ? "text" : "password"}
                      value={identityDraft.password}
                      onChange={(e) =>
                        setIdentityDraft((prev) => ({
                          ...prev,
                          password: e.target.value,
                        }))
                      }
                      placeholder="输入自定义远程连接密码"
                      minLength={4}
                      maxLength={64}
                    />
                    <button
                      type="button"
                      className="tb-btn"
                      onClick={() => setShowPwd((v) => !v)}
                    >
                      {showPwd ? "隐藏" : "显示"}
                    </button>
                    <button
                      type="button"
                      className="tb-btn"
                      disabled={busy}
                      onClick={() => void handleGenPwdInModal()}
                    >
                      随机
                    </button>
                  </div>
                </div>
              </div>
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn-secondary"
                onClick={closeModal}
              >
                关闭
              </button>
              <button
                type="button"
                className="btn-primary modal-save-btn"
                onClick={handleSaveIdentityModal}
              >
                保存
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 B：高级网络与信令 ==================== */}
      {activeModal === "server" && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>🌐 高级网络与信令服务器</strong>
              {cloudPreset?.serverUrl && (
                <button
                  type="button"
                  className="tb-btn"
                  onClick={fillCloudPresetInModal}
                >
                  恢复云端默认
                </button>
              )}
            </div>

            <div className="modal-body">
              <div className="form-grid">
                <div className="field">
                  <label>云端信令服务器地址</label>
                  <input
                    type="text"
                    value={serverDraft.serverUrl}
                    onChange={(e) =>
                      setServerDraft((prev) => ({
                        ...prev,
                        serverUrl: e.target.value,
                      }))
                    }
                    placeholder="wss://your-server.example.com:9443"
                  />
                </div>
                <div className="field">
                  <label>私有服务器 Token（server_token）</label>
                  <input
                    type="password"
                    value={serverDraft.serverToken}
                    onChange={(e) =>
                      setServerDraft((prev) => ({
                        ...prev,
                        serverToken: e.target.value,
                      }))
                    }
                    placeholder="与云服务器 litedesk-server 一致"
                  />
                </div>
                <div className="field">
                  <label>自签 TLS 证书 SHA-256 指纹</label>
                  <input
                    type="text"
                    value={serverDraft.certFingerprint}
                    onChange={(e) =>
                      setServerDraft((prev) => ({
                        ...prev,
                        certFingerprint: e.target.value,
                      }))
                    }
                    placeholder="AA:BB:CC:..."
                  />
                </div>
                <div className="checkbox-row">
                  <label>
                    <input
                      type="checkbox"
                      checked={serverDraft.insecureTls}
                      onChange={(e) =>
                        setServerDraft((prev) => ({
                          ...prev,
                          insecureTls: e.target.checked,
                        }))
                      }
                    />
                    开发调试：跳过 TLS 指纹校验
                  </label>
                </div>
              </div>
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn-secondary"
                onClick={closeModal}
              >
                关闭
              </button>
              <button
                type="button"
                className="btn-primary modal-save-btn"
                onClick={handleSaveServerModal}
              >
                保存
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 C：运行日志 ==================== */}
      {activeModal === "logs" && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal-dialog wide" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>📜 被控端运行日志</strong>
            </div>

            <div className="modal-body">
              <pre className="host-log-box modal-logs">
                {status && status.recentLogs.length > 0
                  ? status.recentLogs.join("\n")
                  : "暂无日志输出，开启共享本机后将实时显示连接与会话状态。"}
              </pre>
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn-primary modal-save-btn"
                onClick={closeModal}
              >
                关闭
              </button>
            </div>
          </div>
        </div>
      )}
    </form>
  );
};
