import React, { useEffect, useState } from "react";
import {
  summarizePermissionsNatural,
  type ClientPlatform,
  type ConnectionProfile,
  type FpsPreset,
  type QualityPreset,
  type SessionPermissions,
  type SessionRole,
} from "../types/protocol";
import type { SessionPhase } from "../lib/webrtcSession";
import type { UserErrorGuide } from "../lib/errorGuide";
import { validateInviteText, type ParsedInviteLink } from "../lib/inviteLink";
import { formatBytes, type PcUpdateState } from "../lib/pcUpdater";
import type { HostStatusSnapshot, HostUiConfig } from "../lib/hostManager";
import type {
  ClientTrustedHostMeta,
  StorageSecurityInfo,
} from "../lib/trustedStore";
import {
  formatHistoryAuthMethod,
  formatHistoryDuration,
  formatHistoryOutcome,
  formatHistoryPermissions,
  formatHistoryTime,
  type ClientSessionHistoryEntry,
} from "../lib/sessionHistory";
import {
  createPresetId,
  extractServerHostLabel,
  parseHostShareText,
  type ComputerPreset,
} from "../lib/computerPresets";
import {
  FPS_PRESETS,
  QUALITY_PRESETS,
  getQualityMeta,
  normalizeFpsPreset,
  normalizeQualityPreset,
} from "../lib/streamQuality";
import { HostConfigPanel } from "./HostConfigPanel";
import {
  exitAndroidRemote,
  isAndroidHostEnv,
  requestAndroidAutoFill,
  toggleAndroidOrientation,
} from "../lib/signaling";

const ONBOARDING_STORAGE_KEY = "litedesk_onboarding_done_v1";

interface Props {
  platform: ClientPlatform;
  initialProfile: ConnectionProfile;
  cloudPreset?: Partial<ConnectionProfile> | null;
  presets: ComputerPreset[];
  activePresetId: string | null;
  trustedHosts: ClientTrustedHostMeta[];
  clientHistory: ClientSessionHistoryEntry[];
  storageSecurity: StorageSecurityInfo;
  phase: SessionPhase;
  statusText: string;
  errorGuide?: UserErrorGuide | null;
  hostTabSignal?: number;
  focusApprovalSessionId?: string | null;
  incomingInvite?: ParsedInviteLink | null;
  incomingInviteError?: { title: string; detail: string } | null;
  onClearIncomingInvite?: () => void;
  pcUpdate?: PcUpdateState;
  hostSupported?: boolean;
  hostConfig?: HostUiConfig;
  hostStatus?: HostStatusSnapshot | null;
  hostBusy?: boolean;
  hostError?: string;
  onSelectPreset: (presetId: string) => void;
  onConnectPreset: (preset: ComputerPreset) => void;
  onConnectInvite: (invite: ParsedInviteLink) => void;
  onForgetClientTrust: (hostDeviceId: string) => void;
  onSavePreset: (preset: ComputerPreset, isNew: boolean) => void;
  onDeletePreset: (presetId: string) => void;
  onStartOrRestartHost?: (cfg: HostUiConfig) => void;
  onSaveHostConfig?: (cfg: HostUiConfig) => void;
  onStopHost?: () => void;
  onSetHostInputPolicy?: (
    disableMouse: boolean,
    disableKeyboard: boolean,
    allowMultiClient: boolean,
    maxClients: number,
    requireApproval?: boolean,
    multiControllerCollab?: boolean,
    resumeWindowSecs?: number
  ) => void;
  onApproveHostSession?: (
    sessionId: string,
    role: SessionRole,
    permissions: SessionPermissions,
    trustDevice: boolean,
    unattendedAllowed?: boolean
  ) => void;
  onRejectHostSession?: (sessionId: string) => void;
  onUpdateHostSessionPermissions?: (
    sessionId: string,
    role: SessionRole,
    permissions: SessionPermissions
  ) => void;
  onDenyHostControlRequest?: (sessionId: string) => void;
  onKickHostSession?: (sessionId: string) => void;
  onKickAllHostSessions?: () => void;
  onSetHostInputPaused?: (paused: boolean) => void;
  onCreateHostInvite?: (
    label: string,
    role: SessionRole,
    permissions: SessionPermissions,
    ttlSecs: number,
    singleUse: boolean
  ) => void;
  onRevokeHostInvite?: (inviteId: string) => void;
  onTrustActiveHostSession?: (sessionId: string) => void;
  onRenameTrustedDevice?: (deviceKeyId: string, name: string) => void;
  onUpdateTrustedDevicePolicy?: (
    deviceKeyId: string,
    role: SessionRole,
    permissions: SessionPermissions,
    unattendedAllowed: boolean
  ) => void;
  onRemoveTrustedDevice?: (deviceKeyId: string) => void;
  onUpdateHostFileScope?: (receiveDir: string, sharedPaths: string[]) => void;
  onClearHostSessionHistory?: () => void;
  onClearClientHistory: () => void;
  onGenerateHostPassword?: () => Promise<string>;
  onCopyText?: (text: string, label: string) => void;
  onNotify?: (msg: string) => void;
  onCheckUpdate?: (profile: ConnectionProfile) => void;
  onDownloadAndInstallUpdate?: (profile: ConnectionProfile) => void;
  onOpenDiagnostics?: () => void;
  onCancelConnecting?: () => void;
  onConnect: (profile: ConnectionProfile) => void;
}

interface PresetDraft {
  id: string | null;
  name: string;
  deviceId: string;
  password: string;
  rememberPassword: boolean;
  qualityPreset: QualityPreset;
  targetFps: FpsPreset;
  autoAdapt: boolean;
  serverUrl: string;
  serverToken: string;
  certFingerprint: string;
  insecureTls: boolean;
  showPassword: boolean;
  showAdvancedServer: boolean;
}

type ActiveModal = null | "presets" | "stream" | "security" | "android_conn";

export const ConnectScreen: React.FC<Props> = ({
  platform,
  initialProfile,
  cloudPreset,
  presets,
  activePresetId,
  trustedHosts,
  clientHistory,
  storageSecurity,
  phase,
  statusText,
  errorGuide,
  hostTabSignal,
  focusApprovalSessionId,
  incomingInvite,
  incomingInviteError,
  onClearIncomingInvite,
  pcUpdate,
  hostSupported,
  hostConfig,
  hostStatus,
  hostBusy,
  hostError,
  onSelectPreset,
  onConnectPreset,
  onConnectInvite,
  onForgetClientTrust,
  onSavePreset,
  onDeletePreset,
  onStartOrRestartHost,
  onSaveHostConfig,
  onStopHost,
  onSetHostInputPolicy,
  onApproveHostSession,
  onRejectHostSession,
  onUpdateHostSessionPermissions,
  onDenyHostControlRequest,
  onKickHostSession,
  onKickAllHostSessions,
  onSetHostInputPaused,
  onCreateHostInvite,
  onRevokeHostInvite,
  onTrustActiveHostSession,
  onRenameTrustedDevice,
  onUpdateTrustedDevicePolicy,
  onRemoveTrustedDevice,
  onUpdateHostFileScope,
  onClearHostSessionHistory,
  onClearClientHistory,
  onGenerateHostPassword,
  onCopyText,
  onNotify,
  onCheckUpdate,
  onDownloadAndInstallUpdate,
  onOpenDiagnostics,
  onCancelConnecting,
  onConnect,
}) => {
  const [activeTab, setActiveTab] = useState<"control" | "host">("control");
  const [profile, setProfile] = useState<ConnectionProfile>(initialProfile);
  const [activeModal, setActiveModal] = useState<ActiveModal>(null);
  const [presetDraft, setPresetDraft] = useState<PresetDraft | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [inviteInput, setInviteInput] = useState("");
  const [confirmInvite, setConfirmInvite] = useState<ParsedInviteLink | null>(null);
  const [inviteErrorModal, setInviteErrorModal] = useState<{
    title: string;
    detail: string;
  } | null>(null);
  const [expandedClientHistId, setExpandedClientHistId] = useState<string | null>(
    null
  );
  const [showAllClientHist, setShowAllClientHist] = useState(false);
  const [showOnboarding, setShowOnboarding] = useState<boolean>(() => {
    try {
      return localStorage.getItem(ONBOARDING_STORAGE_KEY) !== "1";
    } catch {
      return false;
    }
  });

  const [streamDraft, setStreamDraft] = useState<{
    qualityPreset: QualityPreset;
    targetFps: FpsPreset;
    autoAdapt: boolean;
  }>(() => ({
    qualityPreset: normalizeQualityPreset(
      initialProfile.qualityPreset,
      initialProfile.defaultMode
    ),
    targetFps: normalizeFpsPreset(
      initialProfile.targetFps,
      initialProfile.defaultMode
    ),
    autoAdapt: initialProfile.autoAdapt ?? true,
  }));

  const [securityDraft, setSecurityDraft] = useState({
    serverToken: initialProfile.serverToken || "",
    certFingerprint: initialProfile.certFingerprint || "",
    updateBaseUrl: initialProfile.updateBaseUrl || "",
    insecureTls: Boolean(initialProfile.insecureTls),
  });

  const [androidConnDraft, setAndroidConnDraft] = useState({
    serverUrl: initialProfile.serverUrl || "",
    deviceId: initialProfile.deviceId || "",
    password: initialProfile.password || "",
    rememberPassword: initialProfile.rememberPassword ?? true,
    showPassword: false,
  });

  const hasBuiltInPreset = Boolean(cloudPreset?.serverUrl);
  const inAndroidHost = isAndroidHostEnv();

  useEffect(() => {
    setProfile(initialProfile);
  }, [initialProfile]);

  useEffect(() => {
    if (hostSupported && hostTabSignal && hostTabSignal > 0) {
      setActiveTab("host");
    }
  }, [hostSupported, hostTabSignal]);

  // LINK-01 #3 & #4: System deep-link `litedesk://invite?...` opens the unified confirmation dialog (never auto-connects).
  useEffect(() => {
    if (incomingInvite) {
      setActiveTab("control");
      setInviteErrorModal(null);
      setConfirmInvite(incomingInvite);
    } else if (incomingInviteError) {
      setActiveTab("control");
      setConfirmInvite(null);
      setInviteErrorModal(incomingInviteError);
    }
  }, [incomingInvite, incomingInviteError]);

  const dismissOnboarding = () => {
    setShowOnboarding(false);
    try {
      localStorage.setItem(ONBOARDING_STORAGE_KEY, "1");
    } catch {
      // Ignore
    }
  };

  const busy =
    phase === "signaling" ||
    phase === "waiting_approval" ||
    phase === "negotiating";
  const pendingApprovalCount = hostStatus?.pendingRequests?.length ?? 0;
  const activeHostSessionsCount = hostStatus?.activeSessions?.length ?? 0;
  const activePreset = presets.find((p) => p.id === activePresetId) ?? null;
  const curQuality = normalizeQualityPreset(
    profile.qualityPreset,
    profile.defaultMode
  );
  const curFps = normalizeFpsPreset(profile.targetFps, profile.defaultMode);
  const curAutoAdapt = profile.autoAdapt ?? true;

  const hostOnline = Boolean(
    hostStatus?.online || hostStatus?.elevatedServiceRunning
  );

  const hasUpdateAvailable = Boolean(
    pcUpdate &&
      (pcUpdate.phase === "available" ||
        pcUpdate.phase === "downloading" ||
        pcUpdate.phase === "ready" ||
        pcUpdate.phase === "installing")
  );

  const trustedDeviceSet = new Set(
    trustedHosts.map((t) => t.hostDeviceId.trim())
  );

  // Recent computers sorted directly on first screen (UX-01 #2)
  const recentPresets = [...presets]
    .sort(
      (a, b) =>
        (b.lastConnectedAt ?? b.updatedAt ?? 0) -
        (a.lastConnectedAt ?? a.updatedAt ?? 0)
    )
    .slice(0, 4);

  const controlOnboardingStep =
    phase === "waiting_approval" || phase === "negotiating"
      ? 3
      : inviteInput.trim().length > 0 || Boolean(activePreset)
        ? 2
        : 1;

  // ---- Modal Openers ----
  const openPresetsModal = (openNewEditor = false) => {
    setConfirmDeleteId(null);
    if (openNewEditor) {
      startAddPresetDraft(false);
    } else {
      setPresetDraft(null);
    }
    setActiveModal("presets");
  };

  const openStreamModal = () => {
    setStreamDraft({
      qualityPreset: curQuality,
      targetFps: curFps,
      autoAdapt: curAutoAdapt,
    });
    setActiveModal("stream");
  };

  const openSecurityModal = () => {
    setSecurityDraft({
      serverToken: profile.serverToken || "",
      certFingerprint: profile.certFingerprint || "",
      updateBaseUrl: profile.updateBaseUrl || "",
      insecureTls: Boolean(profile.insecureTls),
    });
    setActiveModal("security");
  };

  const openAndroidConnModal = () => {
    setAndroidConnDraft({
      serverUrl: profile.serverUrl || "",
      deviceId: profile.deviceId || "",
      password: profile.password || "",
      rememberPassword: profile.rememberPassword ?? true,
      showPassword: false,
    });
    setActiveModal("android_conn");
  };

  const closeModal = () => {
    setActiveModal(null);
    setPresetDraft(null);
    setConfirmDeleteId(null);
  };

  // ---- Temporary Invite Quick Connect with Strict Validation & Confirmation (LINK-01 #3, #4, #5) ----
  const handleQuickInviteSubmit = async () => {
    let raw = inviteInput.trim();
    if (!raw) {
      try {
        raw = (await navigator.clipboard.readText()).trim();
        if (raw) setInviteInput(raw);
      } catch {
        onNotify?.("请先粘贴对方发来的临时邀请链接");
        return;
      }
    }
    const validated = validateInviteText(raw);
    if (validated.ok) {
      setInviteErrorModal(null);
      setConfirmInvite(validated.invite);
      return;
    }
    // Also gracefully recognize plain share text if user pasted legacy device ID block
    const legacy = parseHostShareText(raw);
    if (legacy.deviceId && legacy.password) {
      onConnect({
        ...profile,
        deviceId: legacy.deviceId,
        password: legacy.password,
        serverUrl: legacy.serverUrl || profile.serverUrl,
        serverToken: legacy.serverToken || profile.serverToken,
        certFingerprint: legacy.certFingerprint || profile.certFingerprint,
        inviteToken: undefined,
      });
      return;
    }
    setInviteErrorModal({
      title: validated.title,
      detail: validated.detail,
    });
  };

  // ---- Preset Draft Helpers ----
  const startAddPresetDraft = (fromCurrentForm = false) => {
    setConfirmDeleteId(null);
    const defaultServer =
      (fromCurrentForm ? profile.serverUrl : "") ||
      cloudPreset?.serverUrl ||
      profile.serverUrl ||
      "";
    const defaultToken =
      (fromCurrentForm ? profile.serverToken : "") ||
      cloudPreset?.serverToken ||
      profile.serverToken ||
      "";
    const defaultFp =
      (fromCurrentForm ? profile.certFingerprint : "") ||
      cloudPreset?.certFingerprint ||
      profile.certFingerprint ||
      "";
    setPresetDraft({
      id: null,
      name: fromCurrentForm && profile.deviceId ? profile.deviceId : "",
      deviceId: fromCurrentForm ? profile.deviceId : "",
      password: fromCurrentForm ? profile.password : "",
      rememberPassword: profile.rememberPassword ?? true,
      qualityPreset: curQuality,
      targetFps: curFps,
      autoAdapt: curAutoAdapt,
      serverUrl: defaultServer,
      serverToken: defaultToken,
      certFingerprint: defaultFp,
      insecureTls: fromCurrentForm
        ? profile.insecureTls
        : cloudPreset
          ? Boolean(cloudPreset.insecureTls)
          : profile.insecureTls,
      showPassword: false,
      showAdvancedServer: false,
    });
  };

  const startEditPresetDraft = (preset: ComputerPreset) => {
    setConfirmDeleteId(null);
    setPresetDraft({
      id: preset.id,
      name: preset.name,
      deviceId: preset.deviceId,
      password: preset.password,
      rememberPassword: preset.rememberPassword ?? true,
      qualityPreset: preset.qualityPreset || "hd",
      targetFps: preset.targetFps || 60,
      autoAdapt: preset.autoAdapt ?? true,
      serverUrl: preset.serverUrl || cloudPreset?.serverUrl || "",
      serverToken: preset.serverToken || cloudPreset?.serverToken || "",
      certFingerprint:
        preset.certFingerprint || cloudPreset?.certFingerprint || "",
      insecureTls: Boolean(preset.insecureTls),
      showPassword: false,
      showAdvancedServer: false,
    });
  };

  const handlePasteShareIntoDraft = async () => {
    if (!presetDraft) return;
    try {
      const clip = await navigator.clipboard.readText();
      const parsed = parseHostShareText(clip);
      if (!parsed.deviceId && !parsed.password && !parsed.serverUrl) {
        onNotify?.("剪贴板中未识别到设备 ID 或连接信息");
        return;
      }
      setPresetDraft((prev) =>
        prev
          ? {
              ...prev,
              name: prev.name || parsed.deviceId || prev.name,
              deviceId: parsed.deviceId || prev.deviceId,
              password: parsed.password ?? prev.password,
              serverUrl: parsed.serverUrl || prev.serverUrl,
              serverToken: parsed.serverToken || prev.serverToken,
              certFingerprint: parsed.certFingerprint || prev.certFingerprint,
            }
          : prev
      );
      onNotify?.("已从剪贴板自动填入电脑连接信息");
    } catch {
      onNotify?.("无法读取剪贴板，请手动粘贴");
    }
  };

  const handleSavePresetDraft = () => {
    if (!presetDraft) return false;
    const deviceId = presetDraft.deviceId.trim();
    if (!deviceId) {
      onNotify?.("请填写目标电脑的设备 ID");
      return false;
    }
    const serverUrl =
      presetDraft.serverUrl.trim() ||
      cloudPreset?.serverUrl ||
      profile.serverUrl.trim();
    if (!serverUrl) {
      onNotify?.("请填写信令服务器地址");
      return false;
    }
    const isNew = !presetDraft.id;
    const existing = presets.find((p) => p.id === presetDraft.id);
    const saved: ComputerPreset = {
      id: presetDraft.id || createPresetId(),
      name: presetDraft.name.trim() || deviceId,
      serverUrl,
      deviceId,
      password: presetDraft.rememberPassword ? presetDraft.password : "",
      serverToken:
        presetDraft.serverToken.trim() || cloudPreset?.serverToken || "",
      certFingerprint:
        presetDraft.certFingerprint.trim() ||
        cloudPreset?.certFingerprint ||
        "",
      insecureTls: presetDraft.insecureTls,
      updateBaseUrl: existing?.updateBaseUrl || cloudPreset?.updateBaseUrl || "",
      defaultMode:
        presetDraft.targetFps >= 60 ? "smooth_low_latency" : "office_clarity",
      qualityPreset: presetDraft.qualityPreset,
      targetFps: presetDraft.targetFps,
      autoAdapt: presetDraft.autoAdapt,
      rememberPassword: presetDraft.rememberPassword,
      updatedAt: Date.now(),
      lastConnectedAt: existing?.lastConnectedAt,
    };
    onSavePreset(saved, isNew);
    setPresetDraft(null);
    return true;
  };

  const handleSaveStreamModal = () => {
    const nextProfile: ConnectionProfile = {
      ...profile,
      qualityPreset: streamDraft.qualityPreset,
      targetFps: streamDraft.targetFps,
      autoAdapt: streamDraft.autoAdapt,
      defaultMode:
        streamDraft.targetFps >= 60 ? "smooth_low_latency" : "office_clarity",
    };
    setProfile(nextProfile);
    if (!inAndroidHost && activePreset) {
      onSavePreset(
        {
          ...activePreset,
          qualityPreset: streamDraft.qualityPreset,
          targetFps: streamDraft.targetFps,
          autoAdapt: streamDraft.autoAdapt,
          defaultMode: nextProfile.defaultMode,
          updatedAt: Date.now(),
        },
        false
      );
    } else {
      onNotify?.(
        `已保存画面偏好：${getQualityMeta(streamDraft.qualityPreset).label} · ${streamDraft.targetFps}帧`
      );
    }
    closeModal();
  };

  const handleSaveSecurityModal = () => {
    const nextProfile: ConnectionProfile = {
      ...profile,
      serverToken: securityDraft.serverToken.trim(),
      certFingerprint: securityDraft.certFingerprint.trim(),
      updateBaseUrl: securityDraft.updateBaseUrl.trim(),
      insecureTls: securityDraft.insecureTls,
    };
    setProfile(nextProfile);
    if (!inAndroidHost && activePreset) {
      onSavePreset(
        {
          ...activePreset,
          serverToken: nextProfile.serverToken,
          certFingerprint: nextProfile.certFingerprint,
          updateBaseUrl: nextProfile.updateBaseUrl,
          insecureTls: nextProfile.insecureTls,
          updatedAt: Date.now(),
        },
        false
      );
    } else {
      onNotify?.("已保存高级网络与安全配置");
    }
    closeModal();
  };

  const handleFillCloudInSecurity = () => {
    if (!cloudPreset) return;
    setSecurityDraft({
      serverToken: cloudPreset.serverToken ?? "",
      certFingerprint: cloudPreset.certFingerprint ?? "",
      updateBaseUrl: cloudPreset.updateBaseUrl ?? "",
      insecureTls: Boolean(cloudPreset.insecureTls),
    });
    setProfile((prev) => ({
      ...prev,
      serverUrl: cloudPreset.serverUrl || prev.serverUrl,
      deviceId: prev.deviceId || cloudPreset.deviceId || "",
      serverToken: cloudPreset.serverToken ?? "",
      certFingerprint: cloudPreset.certFingerprint ?? "",
      updateBaseUrl: cloudPreset.updateBaseUrl ?? "",
      insecureTls: Boolean(cloudPreset.insecureTls),
    }));
    onNotify?.("已填入云端默认配置，点击保存生效");
  };

  const handleFillLocalInSecurity = () => {
    setSecurityDraft((prev) => ({ ...prev, insecureTls: true }));
    setProfile((prev) => ({
      ...prev,
      serverUrl: "wss://127.0.0.1:9443",
      insecureTls: true,
    }));
    onNotify?.("已填入本机调试地址");
  };

  const handleSaveAndroidConnModal = () => {
    if (
      !androidConnDraft.serverUrl.trim() ||
      !androidConnDraft.deviceId.trim()
    ) {
      onNotify?.("请填写信令服务器地址和设备 ID");
      return;
    }
    setProfile((prev) => ({
      ...prev,
      serverUrl: androidConnDraft.serverUrl.trim(),
      deviceId: androidConnDraft.deviceId.trim(),
      password: androidConnDraft.password,
      rememberPassword: androidConnDraft.rememberPassword,
    }));
    onNotify?.("已保存连接参数");
    closeModal();
  };

  const handleConnectSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const isTrusted = trustedDeviceSet.has(profile.deviceId.trim());
    if (
      !profile.serverUrl.trim() ||
      !profile.deviceId.trim() ||
      (!profile.password.trim() && !isTrusted)
    ) {
      if (inAndroidHost) {
        openAndroidConnModal();
      } else if (activePreset) {
        startEditPresetDraft(activePreset);
        setActiveModal("presets");
      } else {
        openPresetsModal(true);
      }
      onNotify?.("请先补充目标电脑的设备 ID 与访问密码，或使用上方临时邀请");
      return;
    }
    onConnect(profile);
  };

  const curQualityMeta = getQualityMeta(curQuality);

  return (
    <div className="connect-page">
      <div className="connect-card">
        {/* ==================== 简洁顶栏（UX-01：隐藏底层证书/更新到二级设置） ==================== */}
        <div className="brand-row">
          <div className="brand-left">
            <h1 className="brand-title">LiteDesk 远程协助</h1>
            <div className="brand-sub-badges">
              {hostSupported && hostOnline && (
                <span className="brand-badge ok">
                  {activeHostSessionsCount > 0
                    ? `本机共享中 (${activeHostSessionsCount}台)`
                    : "本机在线"}
                </span>
              )}
              <span className="brand-badge">
                {platform === "android"
                  ? "Android 端"
                  : pcUpdate?.currentVersion
                    ? `v${pcUpdate.currentVersion}`
                    : `${platform.toUpperCase()} 端`}
              </span>
            </div>
          </div>

          <div className="brand-badges">
            {hasUpdateAvailable && pcUpdate?.info && (
              <button
                type="button"
                className="brand-update-btn has-new"
                onClick={openSecurityModal}
              >
                ⬆ v{pcUpdate.info.versionName}
              </button>
            )}
            <button
              type="button"
              className="brand-update-btn"
              onClick={openSecurityModal}
              title="高级网络设置、安全存储与版本更新"
            >
              ⚙️ 设置
            </button>
          </div>
        </div>

        {/* ==================== 一级双任务切换（UX-01 #1） ==================== */}
        {hostSupported && (
          <div className="top-mode-tabs">
            <button
              type="button"
              className={`top-mode-tab ${activeTab === "control" ? "active" : ""}`}
              onClick={() => setActiveTab("control")}
            >
              🖥️ 连接一台电脑
            </button>
            <button
              type="button"
              className={`top-mode-tab ${activeTab === "host" ? "active" : ""}`}
              onClick={() => setActiveTab("host")}
            >
              <span>📡 这台电脑</span>
              {pendingApprovalCount > 0 ? (
                <span className="tab-alert-pill">🔔 {pendingApprovalCount}</span>
              ) : (
                hostOnline && <span className="tab-live-dot" />
              )}
            </button>
          </div>
        )}

        {hostSupported && activeTab === "host" && hostConfig ? (
          <HostConfigPanel
            config={hostConfig}
            status={hostStatus ?? null}
            cloudPreset={cloudPreset}
            busy={Boolean(hostBusy)}
            errorText={hostError || ""}
            focusApprovalSessionId={focusApprovalSessionId}
            showOnboarding={showOnboarding}
            onDismissOnboarding={dismissOnboarding}
            onStartOrRestart={(c) => onStartOrRestartHost?.(c)}
            onSaveOnly={(c) => onSaveHostConfig?.(c)}
            onStop={() => onStopHost?.()}
            onSetInputPolicy={(m, k, multi, maxC, appr, collab, resWin) =>
              onSetHostInputPolicy?.(m, k, multi, maxC, appr, collab, resWin)
            }
            onApproveSession={(sid, role, perms, trust, unattended) =>
              onApproveHostSession?.(sid, role, perms, trust, unattended)
            }
            onRejectSession={(sid) => onRejectHostSession?.(sid)}
            onUpdateSessionPermissions={(sid, role, perms) =>
              onUpdateHostSessionPermissions?.(sid, role, perms)
            }
            onDenyControlRequest={(sid) => onDenyHostControlRequest?.(sid)}
            onKickSession={(sid) => onKickHostSession?.(sid)}
            onKickAllSessions={() => onKickAllHostSessions?.()}
            onSetInputPaused={(paused) => onSetHostInputPaused?.(paused)}
            onCreateInvite={(label, role, perms, ttl, single) =>
              onCreateHostInvite?.(label, role, perms, ttl, single)
            }
            onRevokeInvite={(id) => onRevokeHostInvite?.(id)}
            onTrustActiveSession={(sid) => onTrustActiveHostSession?.(sid)}
            onRenameTrustedDevice={(id, name) =>
              onRenameTrustedDevice?.(id, name)
            }
            onUpdateTrustedDevicePolicy={(id, role, perms, unattended) =>
              onUpdateTrustedDevicePolicy?.(id, role, perms, unattended)
            }
            onRemoveTrustedDevice={(id) => onRemoveTrustedDevice?.(id)}
            onUpdateFileScope={(dir, paths) =>
              onUpdateHostFileScope?.(dir, paths)
            }
            onClearSessionHistory={() => onClearHostSessionHistory?.()}
            onGeneratePassword={() =>
              onGenerateHostPassword ? onGenerateHostPassword() : Promise.resolve("")
            }
            onCopyText={(t, l) => onCopyText?.(t, l)}
          />
        ) : (
          <form className="control-tab-body" onSubmit={handleConnectSubmit}>
            {/* ==================== UX-02：首次连接三步引导 ==================== */}
            {showOnboarding && (
              <div className="onboarding-card">
                <div className="onboarding-head">
                  <strong>✨ 首次连接另一台电脑（三步完成）</strong>
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={dismissOnboarding}
                  >
                    跳过引导
                  </button>
                </div>
                <div className="onboarding-steps">
                  <div
                    className={`onboarding-step ${controlOnboardingStep >= 1 ? "active" : ""}`}
                  >
                    <span>1</span> 粘贴邀请或选设备
                  </div>
                  <div
                    className={`onboarding-step ${controlOnboardingStep >= 2 ? "active" : ""}`}
                  >
                    <span>2</span> 点击立即连接
                  </div>
                  <div
                    className={`onboarding-step ${controlOnboardingStep >= 3 ? "active" : ""}`}
                  >
                    <span>3</span> 等待对方同意
                  </div>
                </div>
              </div>
            )}

            {/* ==================== PRIV-03：临时邀请快捷入口（免输长期密码） ==================== */}
            <div className="quick-invite-box">
              <div className="quick-invite-head">
                <strong>🎟 通过临时邀请连接（免输密码）</strong>
                <span className="update-meta">支持对方生成的限时邀请链接</span>
              </div>
              <div className="input-with-actions">
                <input
                  type="text"
                  value={inviteInput}
                  onChange={(e) => setInviteInput(e.target.value)}
                  placeholder="粘贴 litedesk://invite?... 邀请链接"
                  disabled={busy}
                />
                <button
                  type="button"
                  className="tb-btn connect-chip"
                  disabled={busy}
                  onClick={() => void handleQuickInviteSubmit()}
                >
                  {inviteInput.trim() ? "立即加入" : "📋 粘贴并连接"}
                </button>
              </div>
            </div>

            {/* ==================== UX-01 #2：最近设备直接一键连接（不强制进管理弹窗） ==================== */}
            {!inAndroidHost ? (
              <div className="recent-devices-section">
                <div className="recent-devices-head">
                  <strong>💻 最近使用的电脑</strong>
                  <div className="fold-header-right">
                    <button
                      type="button"
                      className="tb-btn preset-add-btn"
                      disabled={busy}
                      onClick={() => openPresetsModal(true)}
                    >
                      + 添加电脑
                    </button>
                    {presets.length > 0 && (
                      <button
                        type="button"
                        className="tb-btn"
                        disabled={busy}
                        onClick={() => openPresetsModal(false)}
                      >
                        管理全部 ({presets.length})
                      </button>
                    )}
                  </div>
                </div>

                {recentPresets.length === 0 ? (
                  <div className="preset-empty">
                    还没有保存常用电脑。你可以直接粘贴上方的临时邀请链接，或点击「+ 添加电脑」录入设备。
                  </div>
                ) : (
                  <div className="recent-devices-list">
                    {recentPresets.map((item) => {
                      const isSelected = item.id === activePresetId;
                      const isTrusted = trustedDeviceSet.has(
                        item.deviceId.trim()
                      );
                      return (
                        <div
                          key={item.id}
                          className={`preset-card ${isSelected ? "active" : ""}`}
                          onClick={() => onSelectPreset(item.id)}
                        >
                          <div className="preset-card-main">
                            <div className="preset-card-title-row">
                              <span className="preset-card-name">
                                {item.name}
                              </span>
                              {isTrusted ? (
                                <span className="preset-badge ok">
                                  🔑 已信任
                                </span>
                              ) : item.password ? (
                                <span className="preset-badge muted">
                                  已存密码
                                </span>
                              ) : (
                                <span className="preset-badge warn">
                                  需密码/邀请
                                </span>
                              )}
                            </div>
                            <div className="preset-card-meta">
                              <span>{item.deviceId}</span>
                              <span>·</span>
                              <span>
                                {getQualityMeta(item.qualityPreset).label}{" "}
                                {item.targetFps}帧
                              </span>
                            </div>
                          </div>

                          <div
                            className="preset-card-actions"
                            onClick={(e) => e.stopPropagation()}
                          >
                            <button
                              type="button"
                              className="tb-btn connect-chip"
                              disabled={busy}
                              onClick={() => onConnectPreset(item)}
                            >
                              连接
                            </button>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            ) : (
              <div className="active-target-card">
                <div className="active-target-top">
                  <div className="active-target-info">
                    <span className="active-target-label">当前目标电脑</span>
                    <strong className="active-target-name">
                      {profile.presetName || profile.deviceId || "未选择电脑"}
                    </strong>
                  </div>
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={openAndroidConnModal}
                  >
                    修改参数 ▸
                  </button>
                </div>
                <div className="active-target-meta">
                  <span>{curQualityMeta.outcomeTitle}</span>
                  <span>·</span>
                  <span>{curFps}帧</span>
                  {curAutoAdapt && <span>· ⚡优先保持低延迟</span>}
                </div>
              </div>
            )}

            {/* ==================== 二级偏好入口与主连接按钮 ==================== */}
            <div className="secondary-pref-row">
              <button
                type="button"
                className="tb-btn"
                onClick={openStreamModal}
              >
                🎨 画面偏好：{curQualityMeta.label} · {curFps}帧
                {curAutoAdapt ? " · 低延迟" : ""} ▸
              </button>
              {busy && onCancelConnecting && (
                <button
                  type="button"
                  className="tb-btn danger-text"
                  onClick={onCancelConnecting}
                >
                  取消连接
                </button>
              )}
            </div>

            {inAndroidHost && (
              <>
                <div className="actions-row">
                  <button type="submit" className="btn-primary" disabled={busy}>
                    {phase === "waiting_approval"
                      ? "等待对方确认授权..."
                      : busy
                        ? "正在连接..."
                        : "立即连接"}
                  </button>
                  {!busy && (
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => requestAndroidAutoFill()}
                    >
                      同步电脑配置
                    </button>
                  )}
                </div>
                <div className="actions-row">
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => toggleAndroidOrientation()}
                  >
                    🔄 切换横竖屏
                  </button>
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => exitAndroidRemote()}
                  >
                    ← 返回 Antigravity
                  </button>
                </div>
              </>
            )}

            {/* ==================== HIST-01：控制端本机最近连接记录（不含密码/内容） ==================== */}
            {clientHistory.length > 0 && (
              <div className="client-history-card">
                <div className="recent-devices-head">
                  <strong>🕒 最近连接记录</strong>
                  <button
                    type="button"
                    className="tb-btn danger-text"
                    onClick={onClearClientHistory}
                  >
                    清空记录
                  </button>
                </div>
                <div className="history-list">
                  {(showAllClientHist
                    ? clientHistory
                    : clientHistory.slice(0, 3)
                  ).map((h) => {
                    const badge = formatHistoryOutcome(h.outcome);
                    const expanded = expandedClientHistId === h.id;
                    return (
                      <div
                        key={h.id}
                        className={`history-row ${expanded ? "expanded" : ""}`}
                      >
                        <button
                          type="button"
                          className="history-row-summary"
                          onClick={() =>
                            setExpandedClientHistId(expanded ? null : h.id)
                          }
                        >
                          <div className="history-row-main">
                            <strong>{h.peerName || h.peerDeviceId}</strong>
                            <span className={`preset-badge ${badge.tone}`}>
                              {badge.label}
                            </span>
                          </div>
                          <div className="history-row-meta">
                            <span>{formatHistoryTime(h.startedAtMs)}</span>
                            <span>·</span>
                            <span>{formatHistoryDuration(h.durationSecs)}</span>
                            <span>{expanded ? "▴" : "▾"}</span>
                          </div>
                        </button>
                        {expanded && (
                          <div className="history-row-detail">
                            <div>
                              设备 ID：{h.peerDeviceId} · 方式：
                              {formatHistoryAuthMethod(h.authMethod)} · 角色：
                              {h.role === "controller" ? "控制者" : "仅查看"}
                            </div>
                            <div>
                              本次权限：{formatHistoryPermissions(h.permissions)}
                            </div>
                            {h.failureReason && (
                              <div className="history-reason">
                                原因：{h.failureReason}
                              </div>
                            )}
                          </div>
                        )}
                      </div>
                    );
                  })}
                  {clientHistory.length > 3 && (
                    <button
                      type="button"
                      className="inline-link-btn"
                      onClick={() => setShowAllClientHist((v) => !v)}
                    >
                      {showAllClientHist
                        ? "收起记录"
                        : `查看全部 ${clientHistory.length} 条记录 ▾`}
                    </button>
                  )}
                </div>
              </div>
            )}
          </form>
        )}

        {/* ==================== 错误引导与诊断入口（RL-03 & INFO-02） ==================== */}
        {activeTab === "control" && phase === "error" && errorGuide ? (
          <div className="error-guide-card">
            <div className="error-guide-head">
              <strong>⚠️ {errorGuide.title}</strong>
            </div>
            <p className="error-guide-summary">{errorGuide.summary}</p>
            <div className="error-guide-actions">
              {errorGuide.nextActionKind === "retry" && (
                <button
                  type="button"
                  className="tb-btn connect-chip"
                  onClick={() => onConnect(profile)}
                >
                  {errorGuide.nextActionLabel}
                </button>
              )}
              {errorGuide.nextActionKind === "paste_invite" && (
                <button
                  type="button"
                  className="tb-btn connect-chip"
                  onClick={() => void handleQuickInviteSubmit()}
                >
                  {errorGuide.nextActionLabel}
                </button>
              )}
              {errorGuide.nextActionKind === "edit_preset" && (
                <button
                  type="button"
                  className="tb-btn connect-chip"
                  onClick={() => {
                    if (inAndroidHost) {
                      openAndroidConnModal();
                    } else if (activePreset) {
                      startEditPresetDraft(activePreset);
                      setActiveModal("presets");
                    } else {
                      openPresetsModal(true);
                    }
                  }}
                >
                  {errorGuide.nextActionLabel}
                </button>
              )}
              {errorGuide.nextActionKind === "open_security" && (
                <button
                  type="button"
                  className="tb-btn connect-chip"
                  onClick={openSecurityModal}
                >
                  {errorGuide.nextActionLabel}
                </button>
              )}
              {onOpenDiagnostics && (
                <button
                  type="button"
                  className="tb-btn"
                  onClick={onOpenDiagnostics}
                >
                  📊 查看诊断报告
                </button>
              )}
            </div>
            <details className="error-guide-details">
              <summary>查看技术详情</summary>
              <code>{errorGuide.technicalDetail}</code>
            </details>
          </div>
        ) : (
          activeTab === "control" &&
          statusText && (
            <div className={`status-banner ${phase === "error" ? "error" : ""}`}>
              {statusText}
            </div>
          )
        )}
      </div>

      {/* ==================== 弹窗 I-1：临时邀请确认（LINK-01 #3, #4, #5 — 绝不自动直连） ==================== */}
      {confirmInvite && (
        <div
          className="modal-backdrop"
          onClick={() => {
            setConfirmInvite(null);
            onClearIncomingInvite?.();
          }}
        >
          <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>🎟 确认临时邀请连接</strong>
              <span className="preset-badge current">
                {confirmInvite.role === "viewer" ? "👁 仅查看" : "🎮 允许控制"}
              </span>
            </div>

            <div className="modal-body">
              <div className="form-grid">
                <div className="perm-summary-callout">
                  📋 <strong>申请角色与权限：</strong>
                  {summarizePermissionsNatural(
                    confirmInvite.role,
                    confirmInvite.permissions
                  )}
                </div>

                <div className="invite-confirm-meta">
                  <div>
                    <span>目标电脑</span>
                    <strong>{confirmInvite.hostName}</strong>
                  </div>
                  <div>
                    <span>设备 ID</span>
                    <code>{confirmInvite.deviceId}</code>
                  </div>
                  <div>
                    <span>信令服务器</span>
                    <code>
                      {confirmInvite.serverUrl
                        ? extractServerHostLabel(confirmInvite.serverUrl)
                        : "继承当前配置"}
                    </code>
                  </div>
                  {confirmInvite.expiresAtMs && (
                    <div>
                      <span>有效期剩余</span>
                      <strong>
                        {Math.max(
                          1,
                          Math.ceil(
                            (confirmInvite.expiresAtMs - Date.now()) / 60000
                          )
                        )}{" "}
                        分钟
                      </strong>
                    </div>
                  )}
                </div>

                <div className="update-meta">
                  🔒 该邀请不含长期密码；点击下方按钮后将向对方电脑发起申请，实际权限仍以对方确认结果为准。
                </div>
              </div>
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn-secondary"
                onClick={() => {
                  setConfirmInvite(null);
                  onClearIncomingInvite?.();
                }}
              >
                取消
              </button>
              <button
                type="button"
                className="btn-primary modal-save-btn"
                onClick={() => {
                  const chosen = confirmInvite;
                  setConfirmInvite(null);
                  setInviteInput("");
                  onClearIncomingInvite?.();
                  onConnectInvite(chosen);
                }}
              >
                向对方发起连接申请
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 I-2：异常邀请链接校验提示（LINK-01 #4） ==================== */}
      {inviteErrorModal && (
        <div
          className="modal-backdrop"
          onClick={() => {
            setInviteErrorModal(null);
            onClearIncomingInvite?.();
          }}
        >
          <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>⚠️ {inviteErrorModal.title}</strong>
            </div>
            <div className="modal-body">
              <div className="status-banner error">{inviteErrorModal.detail}</div>
              <div className="update-meta" style={{ marginTop: 8 }}>
                为保护安全，系统已阻止本次自动连接。请让对方电脑在「这台电脑 → 邀请共享」重新生成链接，再扫码或粘贴重试。
              </div>
            </div>
            <div className="modal-footer">
              <button
                type="button"
                className="btn-primary modal-save-btn"
                onClick={() => {
                  setInviteErrorModal(null);
                  onClearIncomingInvite?.();
                }}
              >
                知道了
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 1：管理全部电脑预设 ==================== */}
      {activeModal === "presets" && !inAndroidHost && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div
            className="modal-dialog wide"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="modal-header">
              <div className="modal-title-row">
                <strong>
                  {presetDraft
                    ? presetDraft.id
                      ? "✏️ 编辑电脑配置"
                      : "➕ 添加常用电脑"
                    : "💻 全部已保存电脑"}
                </strong>
                {!presetDraft && (
                  <span className="preset-count">{presets.length}</span>
                )}
              </div>
              <div className="modal-header-actions">
                {presetDraft ? (
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={() => void handlePasteShareIntoDraft()}
                  >
                    📋 粘贴连接信息
                  </button>
                ) : (
                  <button
                    type="button"
                    className="tb-btn preset-add-btn"
                    onClick={() => startAddPresetDraft(false)}
                  >
                    + 添加电脑
                  </button>
                )}
              </div>
            </div>

            <div className="modal-body">
              {presetDraft ? (
                <div className="form-grid">
                  <div className="row-2">
                    <div className="field">
                      <label>电脑备注名称</label>
                      <input
                        type="text"
                        value={presetDraft.name}
                        onChange={(e) =>
                          setPresetDraft((prev) =>
                            prev ? { ...prev, name: e.target.value } : prev
                          )
                        }
                        placeholder="如：家里主机 / 公司电脑"
                      />
                    </div>
                    <div className="field">
                      <label>设备 ID（必填）</label>
                      <input
                        type="text"
                        value={presetDraft.deviceId}
                        onChange={(e) =>
                          setPresetDraft((prev) =>
                            prev ? { ...prev, deviceId: e.target.value } : prev
                          )
                        }
                        placeholder="例如 pc-office-1a2b"
                      />
                    </div>
                  </div>

                  <div className="field">
                    <label>访问密码（已信任设备可留空）</label>
                    <div className="input-with-actions">
                      <input
                        type={presetDraft.showPassword ? "text" : "password"}
                        value={presetDraft.password}
                        onChange={(e) =>
                          setPresetDraft((prev) =>
                            prev ? { ...prev, password: e.target.value } : prev
                          )
                        }
                        placeholder="输入对方电脑设置的访问密码"
                      />
                      <button
                        type="button"
                        className="tb-btn"
                        onClick={() =>
                          setPresetDraft((prev) =>
                            prev
                              ? { ...prev, showPassword: !prev.showPassword }
                              : prev
                          )
                        }
                      >
                        {presetDraft.showPassword ? "隐藏" : "显示"}
                      </button>
                    </div>
                  </div>

                  <div className="checkbox-row">
                    <label>
                      <input
                        type="checkbox"
                        checked={presetDraft.rememberPassword}
                        onChange={(e) =>
                          setPresetDraft((prev) =>
                            prev
                              ? { ...prev, rememberPassword: e.target.checked }
                              : prev
                          )
                        }
                      />
                      记住密码（本地应用配置存储，非系统凭据库）
                    </label>
                  </div>

                  <button
                    type="button"
                    className="tb-btn"
                    onClick={() =>
                      setPresetDraft((prev) =>
                        prev
                          ? {
                              ...prev,
                              showAdvancedServer: !prev.showAdvancedServer,
                            }
                          : prev
                      )
                    }
                  >
                    {presetDraft.showAdvancedServer
                      ? "▲ 收起自定义服务器与指纹"
                      : "▼ 高级：自定义服务器地址 / Token / 指纹"}
                  </button>

                  {presetDraft.showAdvancedServer && (
                    <div className="form-grid">
                      <div className="field">
                        <label>信令服务器地址</label>
                        <input
                          type="text"
                          value={presetDraft.serverUrl}
                          onChange={(e) =>
                            setPresetDraft((prev) =>
                              prev ? { ...prev, serverUrl: e.target.value } : prev
                            )
                          }
                          placeholder={
                            cloudPreset?.serverUrl || "wss://your-server.example.com:9443"
                          }
                        />
                      </div>
                      <div className="row-2">
                        <div className="field">
                          <label>服务器 Token（可选）</label>
                          <input
                            type="password"
                            value={presetDraft.serverToken}
                            onChange={(e) =>
                              setPresetDraft((prev) =>
                                prev
                                  ? { ...prev, serverToken: e.target.value }
                                  : prev
                              )
                            }
                            placeholder="默认继承云端配置"
                          />
                        </div>
                        <div className="field">
                          <label>TLS 证书指纹（可选）</label>
                          <input
                            type="text"
                            value={presetDraft.certFingerprint}
                            onChange={(e) =>
                              setPresetDraft((prev) =>
                                prev
                                  ? { ...prev, certFingerprint: e.target.value }
                                  : prev
                              )
                            }
                            placeholder="AA:BB:CC:..."
                          />
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              ) : presets.length === 0 ? (
                <div className="preset-empty">
                  暂无已保存的电脑，请点击右上角「+ 添加电脑」。
                </div>
              ) : (
                <div className="preset-list modal-list">
                  {presets.map((item) => {
                    const isSelected = item.id === activePresetId;
                    const isConfirmingDel = confirmDeleteId === item.id;
                    const isTrusted = trustedDeviceSet.has(item.deviceId.trim());
                    return (
                      <div
                        key={item.id}
                        className={`preset-card ${isSelected ? "active" : ""}`}
                        onClick={() => {
                          setConfirmDeleteId(null);
                          onSelectPreset(item.id);
                        }}
                      >
                        <div className="preset-card-main">
                          <div className="preset-card-title-row">
                            <span className="preset-card-name">{item.name}</span>
                            {isTrusted && (
                              <span className="preset-badge ok">🔑 已信任</span>
                            )}
                          </div>
                          <div className="preset-card-meta">
                            <span>{item.deviceId}</span>
                            <span>·</span>
                            <span>
                              {getQualityMeta(item.qualityPreset).label}{" "}
                              {item.targetFps}帧
                            </span>
                            <span>·</span>
                            <span>{extractServerHostLabel(item.serverUrl)}</span>
                          </div>
                        </div>

                        <div
                          className="preset-card-actions"
                          onClick={(e) => e.stopPropagation()}
                        >
                          {isConfirmingDel ? (
                            <>
                              <button
                                type="button"
                                className="tb-btn danger-chip"
                                onClick={() => {
                                  setConfirmDeleteId(null);
                                  onDeletePreset(item.id);
                                }}
                              >
                                确认删
                              </button>
                              <button
                                type="button"
                                className="tb-btn"
                                onClick={() => setConfirmDeleteId(null)}
                              >
                                取消
                              </button>
                            </>
                          ) : (
                            <>
                              <button
                                type="button"
                                className="tb-btn connect-chip"
                                disabled={busy}
                                onClick={() => {
                                  closeModal();
                                  onConnectPreset(item);
                                }}
                              >
                                连接
                              </button>
                              <button
                                type="button"
                                className="tb-btn"
                                disabled={busy}
                                onClick={() => startEditPresetDraft(item)}
                              >
                                编辑
                              </button>
                              <button
                                type="button"
                                className="tb-btn danger-text"
                                disabled={busy}
                                onClick={() => setConfirmDeleteId(item.id)}
                              >
                                删除
                              </button>
                            </>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>

            <div className="modal-footer">
              {presetDraft ? (
                <>
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => {
                      if (presets.length > 0) setPresetDraft(null);
                      else closeModal();
                    }}
                  >
                    返回
                  </button>
                  <button
                    type="button"
                    className="btn-primary modal-save-btn"
                    onClick={() => {
                      if (handleSavePresetDraft()) closeModal();
                    }}
                  >
                    保存
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="btn-primary modal-save-btn"
                  onClick={closeModal}
                >
                  完成
                </button>
              )}
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 2：画面与流畅度偏好（UX-03 渐进披露） ==================== */}
      {activeModal === "stream" && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>🎨 画面清晰度与流畅度偏好</strong>
            </div>

            <div className="modal-body">
              <div className="form-grid">
                <div className="field">
                  <label>优先画面效果（连接后可随时热切）</label>
                  <div className="outcome-quality-grid">
                    {QUALITY_PRESETS.map((q) => (
                      <button
                        key={q.id}
                        type="button"
                        className={`outcome-quality-tile ${
                          streamDraft.qualityPreset === q.id ? "active" : ""
                        }`}
                        onClick={() =>
                          setStreamDraft((prev) => ({
                            ...prev,
                            qualityPreset: q.id,
                          }))
                        }
                      >
                        <strong>{q.outcomeTitle}</strong>
                        <span>{q.desc}</span>
                      </button>
                    ))}
                  </div>
                </div>

                <div className="field">
                  <label>目标帧率上限</label>
                  <div className="mode-pills tri">
                    {FPS_PRESETS.map((fps) => (
                      <button
                        key={fps}
                        type="button"
                        className={`mode-pill ${
                          streamDraft.targetFps === fps ? "active" : ""
                        }`}
                        onClick={() =>
                          setStreamDraft((prev) => ({ ...prev, targetFps: fps }))
                        }
                      >
                        {fps} 帧
                      </button>
                    ))}
                  </div>
                </div>

                <div className="checkbox-row">
                  <label>
                    <input
                      type="checkbox"
                      checked={streamDraft.autoAdapt}
                      onChange={(e) =>
                        setStreamDraft((prev) => ({
                          ...prev,
                          autoAdapt: e.target.checked,
                        }))
                      }
                    />
                    ⚡ 优先保持低延迟（弱网波动时自动调节画质与帧率）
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
                onClick={handleSaveStreamModal}
              >
                保存
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 3：二级系统设置（版本更新、安全存储、信令与证书指纹） ==================== */}
      {activeModal === "security" && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal-dialog wide" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>⚙️ 系统设置、安全与更新</strong>
            </div>

            <div className="modal-body">
              <div className="form-grid">
                {/* 1. 本机安全存储与已信任主机说明（PRIV-04 #4 诚实标注） */}
                <div className="diag-metrics-box">
                  <div className="live-session-head">
                    <strong>🔐 凭据存储方式</strong>
                    <span
                      className={`preset-badge ${
                        storageSecurity.isOsSecure ? "ok" : "muted"
                      }`}
                    >
                      {storageSecurity.label}
                    </span>
                  </div>
                  <div className="update-meta">
                    {storageSecurity.isOsSecure
                      ? "本机已获授的「可信设备」密钥由 Windows 凭据管理器加密保存；普通电脑预设中的密码仅存本机配置文件。"
                      : "当前环境未启用系统安全凭据库，临时信任仅保存在应用本地存储中，建议优先使用一次性临时邀请。"}
                  </div>

                  {trustedHosts.length > 0 && (
                    <div className="invite-list" style={{ marginTop: 6 }}>
                      {trustedHosts.map((th) => (
                        <div key={th.hostDeviceId} className="invite-item-row">
                          <div className="live-session-info">
                            <strong>{th.hostName}</strong>
                            <span className="update-meta">
                              {th.hostDeviceId} · {th.storageLabel}
                            </span>
                          </div>
                          <button
                            type="button"
                            className="tb-btn danger-text"
                            onClick={() => onForgetClientTrust(th.hostDeviceId)}
                          >
                            清除本机信任
                          </button>
                        </div>
                      ))}
                    </div>
                  )}
                </div>

                {/* 2. 软件更新（移入二级设置，不挤占首页，UX-01 #4） */}
                {pcUpdate?.supported && (
                  <div className="diag-metrics-box">
                    <div className="live-session-head">
                      <strong>
                        📦 客户端版本（当前 v{pcUpdate.currentVersion || "3.1.0"}）
                      </strong>
                      <div className="live-session-row-actions">
                        {(pcUpdate.phase === "available" ||
                          pcUpdate.phase === "ready") && (
                          <button
                            type="button"
                            className="tb-btn connect-chip"
                            onClick={() => onDownloadAndInstallUpdate?.(profile)}
                          >
                            {pcUpdate.phase === "ready"
                              ? "立即安装"
                              : `下载 v${pcUpdate.info?.versionName ?? ""}`}
                          </button>
                        )}
                        <button
                          type="button"
                          className="tb-btn"
                          disabled={
                            pcUpdate.phase === "checking" ||
                            pcUpdate.phase === "downloading" ||
                            pcUpdate.phase === "installing"
                          }
                          onClick={() => onCheckUpdate?.(profile)}
                        >
                          {pcUpdate.phase === "checking"
                            ? "检查中..."
                            : "检查更新"}
                        </button>
                      </div>
                    </div>
                    {pcUpdate.message && (
                      <div className="update-meta">{pcUpdate.message}</div>
                    )}
                    {pcUpdate.info?.hasUpdate && pcUpdate.info.changelog && (
                      <div className="update-changelog">
                        {pcUpdate.info.changelog}
                      </div>
                    )}
                    {pcUpdate.phase === "downloading" && (
                      <>
                        <div className="update-progress-track">
                          <div
                            className="update-progress-fill"
                            style={{ width: `${pcUpdate.progress.percent}%` }}
                          />
                        </div>
                        <div className="update-meta">
                          正在下载：{pcUpdate.progress.percent}%（
                          {formatBytes(pcUpdate.progress.downloadedBytes)} /{" "}
                          {formatBytes(
                            pcUpdate.progress.totalBytes ||
                              pcUpdate.info?.sizeBytes ||
                              0
                          )}
                          ）
                        </div>
                      </>
                    )}
                  </div>
                )}

                {/* 3. 高级网络与证书指纹（UX-03 #3：默认折叠按需展开） */}
                <details className="advanced-net-details">
                  <summary>🌐 高级网络与服务器证书配置（仅自建服务器需修改）</summary>
                  <div className="form-grid" style={{ marginTop: 10 }}>
                    {!inAndroidHost && (
                      <div className="security-quick-actions">
                        {hasBuiltInPreset ? (
                          <button
                            type="button"
                            className="btn-secondary"
                            onClick={handleFillCloudInSecurity}
                            disabled={busy}
                          >
                            ☁️ 恢复云端默认
                          </button>
                        ) : (
                          <button
                            type="button"
                            className="btn-secondary"
                            onClick={handleFillLocalInSecurity}
                            disabled={busy}
                          >
                            🛠️ 本机调试
                          </button>
                        )}
                        <button
                          type="button"
                          className="btn-secondary"
                          onClick={() => {
                            setShowOnboarding(true);
                            try {
                              localStorage.removeItem(ONBOARDING_STORAGE_KEY);
                            } catch {}
                            onNotify?.("已重新开启首次连接引导");
                            closeModal();
                          }}
                        >
                          ✨ 重新显示新手引导
                        </button>
                      </div>
                    )}

                    <div className="field">
                      <label>私有服务器 Token（server_token）</label>
                      <input
                        type="password"
                        value={securityDraft.serverToken}
                        onChange={(e) =>
                          setSecurityDraft((prev) => ({
                            ...prev,
                            serverToken: e.target.value,
                          }))
                        }
                        placeholder="防止陌生人使用你的信令服务器"
                      />
                    </div>

                    <div className="field">
                      <label>自签 TLS 证书 SHA-256 指纹</label>
                      <input
                        type="text"
                        value={securityDraft.certFingerprint}
                        onChange={(e) =>
                          setSecurityDraft((prev) => ({
                            ...prev,
                            certFingerprint: e.target.value,
                          }))
                        }
                        placeholder="AA:BB:CC:..."
                      />
                    </div>

                    {pcUpdate?.supported && (
                      <div className="field">
                        <label>云端更新服务器地址</label>
                        <input
                          type="text"
                          value={securityDraft.updateBaseUrl}
                          onChange={(e) =>
                            setSecurityDraft((prev) => ({
                              ...prev,
                              updateBaseUrl: e.target.value,
                            }))
                          }
                          placeholder="https://ota.example.com:8765"
                        />
                      </div>
                    )}

                    <div className="checkbox-row">
                      <label>
                        <input
                          type="checkbox"
                          checked={securityDraft.insecureTls}
                          onChange={(e) =>
                            setSecurityDraft((prev) => ({
                              ...prev,
                              insecureTls: e.target.checked,
                            }))
                          }
                        />
                        开发调试：跳过自签 TLS 指纹校验
                      </label>
                    </div>
                  </div>
                </details>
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
                onClick={handleSaveSecurityModal}
              >
                保存配置
              </button>
            </div>
          </div>
        </div>
      )}

      {/* ==================== 弹窗 4：Android WebView 备用连接参数编辑 ==================== */}
      {activeModal === "android_conn" && inAndroidHost && (
        <div className="modal-backdrop" onClick={closeModal}>
          <div className="modal-dialog" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <strong>🔌 连接参数设置</strong>
            </div>

            <div className="modal-body">
              <div className="form-grid">
                <div className="field">
                  <label>信令服务器地址</label>
                  <input
                    type="text"
                    value={androidConnDraft.serverUrl}
                    onChange={(e) =>
                      setAndroidConnDraft((prev) => ({
                        ...prev,
                        serverUrl: e.target.value,
                      }))
                    }
                    placeholder="wss://your-server.example.com:9443"
                  />
                </div>
                <div className="field">
                  <label>被控电脑设备 ID</label>
                  <input
                    type="text"
                    value={androidConnDraft.deviceId}
                    onChange={(e) =>
                      setAndroidConnDraft((prev) => ({
                        ...prev,
                        deviceId: e.target.value,
                      }))
                    }
                    placeholder="例如 pc-workstation-01"
                  />
                </div>
                <div className="field">
                  <label>访问密码</label>
                  <div className="input-with-actions">
                    <input
                      type={androidConnDraft.showPassword ? "text" : "password"}
                      value={androidConnDraft.password}
                      onChange={(e) =>
                        setAndroidConnDraft((prev) => ({
                          ...prev,
                          password: e.target.value,
                        }))
                      }
                      placeholder="输入被控端访问密码"
                    />
                    <button
                      type="button"
                      className="tb-btn"
                      onClick={() =>
                        setAndroidConnDraft((prev) => ({
                          ...prev,
                          showPassword: !prev.showPassword,
                        }))
                      }
                    >
                      {androidConnDraft.showPassword ? "隐藏" : "显示"}
                    </button>
                  </div>
                </div>
                <div className="checkbox-row">
                  <label>
                    <input
                      type="checkbox"
                      checked={androidConnDraft.rememberPassword}
                      onChange={(e) =>
                        setAndroidConnDraft((prev) => ({
                          ...prev,
                          rememberPassword: e.target.checked,
                        }))
                      }
                    />
                    记住密码（本地应用配置存储）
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
                onClick={handleSaveAndroidConnModal}
              >
                保存
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
