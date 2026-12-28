import React, { useEffect, useRef, useState } from "react";
import {
  detectPlatform,
  getAndroidInitialProfile,
  isAndroidHostEnv,
  setNativeFullscreen,
  toggleAndroidOrientation,
} from "./lib/signaling";
import {
  RemoteSessionController,
  type SessionPhase,
} from "./lib/webrtcSession";
import {
  explainConnectionError,
  type DiagnosticContext,
  type UserErrorGuide,
} from "./lib/errorGuide";
import {
  parseApprovalDeepLink,
  validateInviteText,
  type ParsedInviteLink,
} from "./lib/inviteLink";
import {
  deleteTrustedHostCredential,
  getOrCreateClientDeviceId,
  getStorageSecurityInfo,
  listClientTrustedHosts,
  loadTrustedHostToken,
  saveTrustedHostCredential,
  type ClientTrustedHostMeta,
  type StorageSecurityInfo,
} from "./lib/trustedStore";
import {
  checkDesktopUpdate,
  downloadDesktopUpdate,
  getDesktopAppVersion,
  installDesktopUpdate,
  isDesktopUpdaterSupported,
  resolveUpdateBaseUrl,
  type PcUpdateState,
} from "./lib/pcUpdater";
import {
  approveHostSession,
  clearHostSessionHistory,
  createHostInvite,
  denyHostControlRequest,
  generateHostPassword,
  getHostConfig,
  getHostStatus,
  isDesktopHostSupported,
  kickAllHostSessions,
  kickHostSession,
  listenDeepLinkReceived,
  listenHostApprovalRequested,
  listenHostEmergencyStopped,
  listenHostFocusApproval,
  listenHostStatus,
  rejectHostSession,
  removeTrustedDevice,
  renameTrustedDevice,
  revokeHostInvite,
  saveHostConfig,
  setHostInputPaused,
  setHostInputPolicy,
  startLocalHost,
  stopLocalHost,
  takePendingDeepLink,
  trustActiveHostSession,
  updateHostFileScope,
  updateHostSessionPermissions,
  updateTrustedDevicePolicy,
  type HostStatusSnapshot,
  type HostUiConfig,
} from "./lib/hostManager";
import {
  classifyClientOutcome,
  clearClientSessionHistory,
  loadClientSessionHistory,
  recordClientSessionHistory,
  type ClientSessionHistoryEntry,
} from "./lib/sessionHistory";
import {
  extractServerHostLabel,
  loadComputerPresets,
  profileFromPreset,
  saveComputerPresets,
  type ComputerPreset,
} from "./lib/computerPresets";
import {
  extractStreamSettings,
  getQualityMeta,
  legacyModeFromStream,
} from "./lib/streamQuality";
import {
  STANDARD_CONTROL_PERMISSIONS,
  type AndroidNavAction,
  type ClientPlatform,
  type ConnectionProfile,
  type FpsPreset,
  type HudStats,
  type QualityPreset,
  type SessionPermissions,
  type SessionRole,
  type SpecialCombo,
  type StreamSettings,
} from "./types/protocol";
import {
  loadGameModeSettings,
  saveGameModeSettings,
  type GameModeSettings,
} from "./lib/gameMode";
import {
  UniversalGamepadManager,
  type ConnectedGamepadInfo,
} from "./lib/gamepadManager";
import { ConnectScreen } from "./components/ConnectScreen";
import { DiagnosticsModal } from "./components/DiagnosticsModal";
import { FileTransferModal } from "./components/FileTransferModal";
import {
  FloatingToolbar,
  type TouchInputMode,
} from "./components/FloatingToolbar";
import { GameModeOverlay } from "./components/GameModeOverlay";
import { RemoteViewport } from "./components/RemoteViewport";
import { VirtualKeyBar } from "./components/VirtualKeyBar";

const STORAGE_KEY = "litedesk_profile_v1";
const ONBOARDING_STORAGE_KEY = "litedesk_onboarding_done_v1";
const RETRY_DELAYS_SEC = [2, 4, 8, 12];

interface RecoveryState {
  status: "none" | "grace" | "retrying" | "paused" | "reapproval_required";
  attempt: number;
  maxAttempts: number;
  nextRetrySec: number;
  message: string;
  lastReason: string;
  inviteConsumed?: boolean;
}

const INITIAL_RECOVERY: RecoveryState = {
  status: "none",
  attempt: 0,
  maxAttempts: RETRY_DELAYS_SEC.length,
  nextRetrySec: 0,
  message: "",
  lastReason: "",
};

const CLOUD_PRESET: Partial<ConnectionProfile> | null = import.meta.env
  .VITE_DEFAULT_SERVER_URL
  ? {
      serverUrl: String(import.meta.env.VITE_DEFAULT_SERVER_URL).trim(),
      deviceId: String(import.meta.env.VITE_DEFAULT_DEVICE_ID ?? "").trim(),
      serverToken: String(import.meta.env.VITE_DEFAULT_SERVER_TOKEN ?? "").trim(),
      certFingerprint: String(
        import.meta.env.VITE_DEFAULT_CERT_FINGERPRINT ?? ""
      ).trim(),
      updateBaseUrl: String(import.meta.env.VITE_DEFAULT_UPDATE_URL ?? "").trim(),
      insecureTls:
        String(
          import.meta.env.VITE_DEFAULT_INSECURE_TLS ?? "false"
        ).toLowerCase() === "true",
    }
  : null;

function loadSavedProfile(): ConnectionProfile {
  let base = defaultProfile();
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const saved = JSON.parse(raw) as Partial<ConnectionProfile>;
      base = {
        ...base,
        ...saved,
        serverUrl: saved.serverUrl || base.serverUrl,
        deviceId: saved.deviceId || base.deviceId,
        serverToken: saved.serverToken ?? base.serverToken,
        certFingerprint: saved.certFingerprint ?? base.certFingerprint,
        updateBaseUrl: saved.updateBaseUrl || base.updateBaseUrl,
        inviteToken: undefined,
        trustToken: undefined,
      };
    }
  } catch {
    // Ignore storage error
  }
  const androidInit = getAndroidInitialProfile();
  if (androidInit) {
    base = {
      ...base,
      ...androidInit,
      serverUrl: androidInit.serverUrl || base.serverUrl,
      deviceId: androidInit.deviceId || base.deviceId,
      password: androidInit.password ?? base.password,
      serverToken: androidInit.serverToken ?? base.serverToken,
      certFingerprint: androidInit.certFingerprint ?? base.certFingerprint,
      inviteToken: androidInit.inviteToken ?? undefined,
    };
  }
  return base;
}

function defaultProfile(): ConnectionProfile {
  return {
    serverUrl: CLOUD_PRESET?.serverUrl || "wss://127.0.0.1:9443",
    serverToken: CLOUD_PRESET?.serverToken || "",
    certFingerprint: CLOUD_PRESET?.certFingerprint || "",
    updateBaseUrl: CLOUD_PRESET?.updateBaseUrl || "",
    insecureTls: CLOUD_PRESET ? Boolean(CLOUD_PRESET.insecureTls) : true,
    deviceId: CLOUD_PRESET?.deviceId || "",
    password: "",
    clientName: "LiteDesk PC",
    defaultMode: "smooth_low_latency",
    qualityPreset: "hd",
    targetFps: 60,
    autoAdapt: true,
    rememberPassword: true,
  };
}

function initialHudStats(): HudStats {
  return {
    rttMs: 0,
    encodeMs: 0,
    fps: 0,
    bitrateKbps: 0,
    encoderName: "",
    width: 0,
    height: 0,
    connectionType: "探测中",
    isSecureDesktop: false,
    packetLossPct: 0,
    jitterMs: 0,
    autoAdapted: false,
    effectiveQualityLabel: "",
    remoteMouseDisabled: false,
    remoteKeyboardDisabled: false,
    activeClients: 1,
    role: "controller",
    permissions: { ...STANDARD_CONTROL_PERMISSIONS },
    controllerName: "",
    inputPaused: false,
    qualityTier: "measuring",
  };
}

export const App: React.FC = () => {
  const [platform, setPlatform] = useState<ClientPlatform>("web");
  const clientDeviceIdRef = useRef<string>(getOrCreateClientDeviceId());
  const initialStateRef = useRef<{
    profile: ConnectionProfile;
    presets: ComputerPreset[];
    activePresetId: string | null;
  } | null>(null);
  if (!initialStateRef.current) {
    const baseLoaded = loadSavedProfile();
    if (isAndroidHostEnv()) {
      initialStateRef.current = {
        profile: baseLoaded,
        presets: [],
        activePresetId: null,
      };
    } else {
      const { presets: loadedPresets, activeId } = loadComputerPresets(
        baseLoaded,
        CLOUD_PRESET
      );
      const selected = loadedPresets.find((p) => p.id === activeId);
      initialStateRef.current = {
        profile: selected
          ? profileFromPreset(selected, baseLoaded, CLOUD_PRESET)
          : baseLoaded,
        presets: loadedPresets,
        activePresetId: activeId,
      };
    }
  }

  const [profile, setProfile] = useState<ConnectionProfile>(
    initialStateRef.current.profile
  );
  const [presets, setPresets] = useState<ComputerPreset[]>(
    initialStateRef.current.presets
  );
  const [activePresetId, setActivePresetId] = useState<string | null>(
    initialStateRef.current.activePresetId
  );
  const [trustedHosts, setTrustedHosts] = useState<ClientTrustedHostMeta[]>(() =>
    listClientTrustedHosts()
  );
  const [storageSecurity, setStorageSecurity] = useState<StorageSecurityInfo>({
    backend: "app_local_storage",
    label: "检测中...",
    isOsSecure: false,
  });
  const [lastAuthMode, setLastAuthMode] = useState<
    "password" | "invite" | "trusted_device"
  >("password");
  const [showDiagnostics, setShowDiagnostics] = useState(false);
  const [showFileTransfer, setShowFileTransfer] = useState(false);
  const [activeFileTaskCount, setActiveFileTaskCount] = useState(0);
  const [clientHistory, setClientHistory] = useState<ClientSessionHistoryEntry[]>(
    () => loadClientSessionHistory()
  );

  const autoConnectRanRef = useRef(false);
  const [phase, setPhase] = useState<SessionPhase>("idle");
  const [statusText, setStatusText] = useState("");
  const [errorGuide, setErrorGuide] = useState<UserErrorGuide | null>(null);
  const [inRemoteView, setInRemoteView] = useState(false);
  const [recovery, setRecovery] = useState<RecoveryState>(INITIAL_RECOVERY);
  const [hostName, setHostName] = useState("");
  const [remoteStream, setRemoteStream] = useState<MediaStream | null>(null);
  const [streamSettings, setStreamSettings] = useState<StreamSettings>(() =>
    extractStreamSettings(initialStateRef.current!.profile)
  );
  // PRIV-01 & PRIV-02: Both desktop audio and automatic clipboard sync default to OFF.
  const [audioEnabled, setAudioEnabled] = useState(false);
  const [clipboardEnabled, setClipboardEnabled] = useState(false);
  const [touchMode, setTouchMode] = useState<TouchInputMode>("touchpad");
  const [zoomScale, setZoomScale] = useState(1.0);
  const [panMode, setPanMode] = useState(false);
  const [showKeybar, setShowKeybar] = useState(false);
  const [gameModeEnabled, setGameModeEnabled] = useState(false);
  const [gameSettings, setGameSettings] = useState<GameModeSettings>(() =>
    loadGameModeSettings()
  );
  const [connectedGamepads, setConnectedGamepads] = useState<
    ConnectedGamepadInfo[]
  >([]);
  const gamepadMgrRef = useRef<UniversalGamepadManager | null>(null);
  const [fullscreen, setFullscreen] = useState(false);
  const [toast, setToast] = useState("");
  const [hostTabSignal, setHostTabSignal] = useState(0);
  const [focusApprovalSessionId, setFocusApprovalSessionId] = useState<string | null>(
    null
  );
  const [pendingDeepLinkInvite, setPendingDeepLinkInvite] =
    useState<ParsedInviteLink | null>(null);
  const [deepLinkError, setDeepLinkError] = useState<{
    title: string;
    detail: string;
  } | null>(null);
  const [hostConfig, setHostConfig] = useState<HostUiConfig>(() => ({
    serverUrl: CLOUD_PRESET?.serverUrl || "wss://127.0.0.1:9443",
    serverToken: CLOUD_PRESET?.serverToken || "",
    certFingerprint: CLOUD_PRESET?.certFingerprint || "",
    insecureTls: CLOUD_PRESET ? Boolean(CLOUD_PRESET.insecureTls) : true,
    deviceId: "",
    password: "",
    autoStart: false,
    keepRunningOnExit: false,
    disableRemoteMouse: false,
    disableRemoteKeyboard: false,
    allowMultiClient: true,
    maxClients: 4,
    requireApproval: true,
    multiControllerCollab: false,
    resumeWindowSecs: 240,
  }));
  const [hostStatus, setHostStatus] = useState<HostStatusSnapshot | null>(null);
  const [hostBusy, setHostBusy] = useState(false);
  const [hostError, setHostError] = useState("");
  const [pcUpdate, setPcUpdate] = useState<PcUpdateState>(() => ({
    supported: isDesktopUpdaterSupported(),
    currentVersion: "",
    phase: "idle",
    updateSourceUrl: resolveUpdateBaseUrl(
      loadSavedProfile(),
      CLOUD_PRESET?.updateBaseUrl
    ),
    info: null,
    progress: { downloadedBytes: 0, totalBytes: 0, percent: 0 },
    downloadedPath: "",
    message: "",
  }));
  const [hud, setHud] = useState<HudStats>(initialHudStats);

  const sessionRef = useRef<RemoteSessionController | null>(null);
  const toastTimer = useRef<number | null>(null);
  const retryTimerRef = useRef<number | null>(null);
  const retryCountdownRef = useRef<number | null>(null);
  const connectGenRef = useRef<number>(0);
  const inRemoteViewRef = useRef<boolean>(false);
  const audioEnabledRef = useRef<boolean>(audioEnabled);
  const clipboardEnabledRef = useRef<boolean>(clipboardEnabled);
  const streamSettingsRef = useRef<StreamSettings>(streamSettings);
  const profileRef = useRef<ConnectionProfile>(profile);
  const hudRef = useRef<HudStats>(hud);
  const hostNameRef = useRef<string>(hostName);
  const sessionStartedAtRef = useRef<number>(0);
  const sessionHistoryRecordedRef = useRef<boolean>(false);
  const sessionAuthModeRef = useRef<"password" | "invite" | "trusted_device">("password");
  /** RL-04: Memory-only short-lived session recovery token. NEVER persisted or logged. */
  const activeResumeRef = useRef<{
    token: string;
    expiresAtMs: number;
    deviceId: string;
  } | null>(null);
  const fileUnsubRef = useRef<(() => void) | null>(null);

  const getValidResumeToken = (deviceId: string): string | null => {
    const rec = activeResumeRef.current;
    if (!rec) return null;
    if (rec.deviceId !== deviceId.trim()) return null;
    if (Date.now() >= rec.expiresAtMs - 1500) {
      activeResumeRef.current = null;
      return null;
    }
    return rec.token;
  };

  profileRef.current = profile;
  inRemoteViewRef.current = inRemoteView;
  audioEnabledRef.current = audioEnabled;
  clipboardEnabledRef.current = clipboardEnabled;
  streamSettingsRef.current = streamSettings;
  hudRef.current = hud;
  hostNameRef.current = hostName;

  const finalizeClientHistoryOnce = (reason: string, failureDetail?: string | null) => {
    if (sessionHistoryRecordedRef.current || sessionStartedAtRef.current <= 0) {
      return;
    }
    sessionHistoryRecordedRef.current = true;
    const endedAtMs = Date.now();
    const durationSecs = Math.max(
      0,
      Math.round((endedAtMs - sessionStartedAtRef.current) / 1000)
    );
    const updated = recordClientSessionHistory({
      peerName: hostNameRef.current || profileRef.current.presetName || profileRef.current.deviceId,
      peerDeviceId: profileRef.current.deviceId,
      authMethod: sessionAuthModeRef.current,
      role: hudRef.current.role,
      permissions: hudRef.current.permissions,
      startedAtMs: sessionStartedAtRef.current,
      endedAtMs,
      durationSecs,
      outcome: classifyClientOutcome(reason),
      failureReason: failureDetail ?? null,
    });
    setClientHistory(updated);
  };

  const showToast = (msg: string, durationMs = 2400) => {
    setToast(msg);
    if (toastTimer.current !== null) {
      window.clearTimeout(toastTimer.current);
    }
    toastTimer.current = window.setTimeout(() => setToast(""), durationMs);
  };

  const clearRecoveryTimers = () => {
    if (retryTimerRef.current !== null) {
      window.clearTimeout(retryTimerRef.current);
      retryTimerRef.current = null;
    }
    if (retryCountdownRef.current !== null) {
      window.clearInterval(retryCountdownRef.current);
      retryCountdownRef.current = null;
    }
  };

  const handleCheckPcUpdate = async (
    overrideProfile?: ConnectionProfile,
    silent = false
  ) => {
    if (!isDesktopUpdaterSupported()) return;
    const activeProfile = overrideProfile ?? profileRef.current;
    const sourceUrl = resolveUpdateBaseUrl(
      activeProfile,
      CLOUD_PRESET?.updateBaseUrl
    );
    if (!sourceUrl) {
      if (!silent) {
        setPcUpdate((prev) => ({
          ...prev,
          phase: "error",
          message: "请先填写信令服务器或更新服务器地址",
        }));
      }
      return;
    }

    setPcUpdate((prev) => ({
      ...prev,
      phase: "checking",
      updateSourceUrl: sourceUrl,
      message: silent ? prev.message : "正在连接云服务器检查更新...",
    }));

    try {
      const res = await checkDesktopUpdate(sourceUrl, activeProfile.serverToken);
      if (!res.available) {
        setPcUpdate((prev) => ({
          ...prev,
          currentVersion: res.currentVersion || prev.currentVersion,
          phase: silent ? "idle" : "up_to_date",
          info: res,
          message: silent ? "" : "云端暂未发布新安装包",
        }));
        if (!silent) showToast("云端暂未发布新安装包");
        return;
      }

      if (res.hasUpdate) {
        setPcUpdate((prev) => ({
          ...prev,
          currentVersion: res.currentVersion || prev.currentVersion,
          phase: "available",
          info: res,
          downloadedPath:
            prev.info?.versionName === res.versionName ? prev.downloadedPath : "",
          message: `发现新版本 v${res.versionName}`,
        }));
        if (!silent) showToast(`发现新版本 v${res.versionName}`);
      } else {
        setPcUpdate((prev) => ({
          ...prev,
          currentVersion: res.currentVersion || prev.currentVersion,
          phase: "up_to_date",
          info: res,
          message: `当前已是最新版本 (v${res.currentVersion})`,
        }));
        if (!silent) showToast(`当前已是最新版本 v${res.currentVersion}`);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      if (silent) {
        setPcUpdate((prev) => ({ ...prev, phase: "idle" }));
      } else {
        setPcUpdate((prev) => ({
          ...prev,
          phase: "error",
          message: msg,
        }));
        showToast("检查更新失败");
      }
    }
  };

  const handleInstallPcUpdate = async (installerPath?: string) => {
    const targetPath = installerPath || pcUpdate.downloadedPath;
    if (!targetPath) return;
    setPcUpdate((prev) => ({
      ...prev,
      phase: "installing",
      message: "正在启动安装向导并退出当前客户端...",
    }));
    try {
      await installDesktopUpdate(targetPath);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setPcUpdate((prev) => ({
        ...prev,
        phase: "ready",
        message: `启动安装向导失败：${msg}`,
      }));
      showToast("启动安装向导失败");
    }
  };

  const handleDownloadAndInstallPcUpdate = async (
    overrideProfile?: ConnectionProfile
  ) => {
    if (!isDesktopUpdaterSupported()) return;
    if (pcUpdate.downloadedPath && pcUpdate.phase === "ready") {
      await handleInstallPcUpdate(pcUpdate.downloadedPath);
      return;
    }

    const activeProfile = overrideProfile ?? profileRef.current;
    const sourceUrl =
      pcUpdate.updateSourceUrl ||
      resolveUpdateBaseUrl(activeProfile, CLOUD_PRESET?.updateBaseUrl);
    if (!sourceUrl || !pcUpdate.info) {
      await handleCheckPcUpdate(activeProfile, false);
      return;
    }

    setPcUpdate((prev) => ({
      ...prev,
      phase: "downloading",
      progress: {
        downloadedBytes: 0,
        totalBytes: prev.info?.sizeBytes ?? 0,
        percent: 0,
      },
      message: "正在下载更新安装包并校验 SHA-256...",
    }));

    try {
      const savedPath = await downloadDesktopUpdate(
        {
          updateBaseUrl: sourceUrl,
          serverToken: activeProfile.serverToken,
          downloadPath: pcUpdate.info.downloadPath,
          expectedSha256: pcUpdate.info.sha256,
          fileName: pcUpdate.info.fileName,
        },
        (progress) => {
          setPcUpdate((prev) => ({
            ...prev,
            progress,
          }));
        }
      );

      setPcUpdate((prev) => ({
        ...prev,
        phase: "ready",
        downloadedPath: savedPath,
        message: "校验通过，正在启动安装向导...",
      }));
      await handleInstallPcUpdate(savedPath);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setPcUpdate((prev) => ({
        ...prev,
        phase: "error",
        message: msg,
      }));
      showToast("更新下载失败");
    }
  };

  useEffect(() => {
    void getStorageSecurityInfo().then(setStorageSecurity);

    window.__onLiteDeskProfilePush = (profileJson: string) => {
      try {
        const incoming = JSON.parse(profileJson) as Partial<ConnectionProfile>;
        setProfile((prev) => ({
          ...prev,
          ...incoming,
          serverUrl: incoming.serverUrl || prev.serverUrl,
          deviceId: incoming.deviceId || prev.deviceId,
          password: incoming.password ?? prev.password,
          inviteToken: incoming.inviteToken ?? undefined,
        }));
        const label = incoming.presetName || incoming.deviceId;
        showToast(label ? `已切换电脑配置：${label}` : "已自动同步电脑端 LiteDesk 配置");
        if (incoming.autoConnect && incoming.deviceId && (incoming.inviteToken || incoming.password)) {
          window.setTimeout(() => {
            void handleConnect(
              {
                ...profileRef.current,
                ...incoming,
                autoConnect: false,
              },
              false
            );
          }, 120);
        }
      } catch {
        // Ignore malformed
      }
    };

    void detectPlatform().then((p) => {
      setPlatform(p);
      if (p === "android") {
        setShowKeybar(true);
        setTouchMode("touchpad");
        if (isAndroidHostEnv()) {
          setFullscreen(true);
        }
      }
    });

    if (
      isAndroidHostEnv() &&
      !autoConnectRanRef.current &&
      profileRef.current.autoConnect &&
      profileRef.current.serverUrl &&
      profileRef.current.deviceId &&
      (profileRef.current.password || profileRef.current.inviteToken)
    ) {
      autoConnectRanRef.current = true;
      window.setTimeout(() => {
        void handleConnect({ ...profileRef.current, autoConnect: false }, false);
      }, 120);
    }

    if (isDesktopUpdaterSupported()) {
      void getDesktopAppVersion().then((ver) => {
        if (ver) {
          setPcUpdate((prev) => ({ ...prev, currentVersion: ver }));
        }
      });
      void handleCheckPcUpdate(profileRef.current, true);
    }

    let unlistenHost: (() => void) | null = null;
    let unlistenApproval: (() => void) | null = null;
    let unlistenFocusApproval: (() => void) | null = null;
    let unlistenEmergency: (() => void) | null = null;
    let unlistenDeepLink: (() => void) | null = null;

    const handleIncomingDeepLink = (rawUri: string) => {
      const appr = parseApprovalDeepLink(rawUri);
      if (appr) {
        setFocusApprovalSessionId(appr.sessionId);
        setHostTabSignal((n) => n + 1);
        showToast("🔔 已定位到待确认的连接请求", 3200);
        return;
      }
      const checked = validateInviteText(rawUri);
      if (checked.ok) {
        setDeepLinkError(null);
        setPendingDeepLinkInvite(checked.invite);
      } else {
        setPendingDeepLinkInvite(null);
        setDeepLinkError({ title: checked.title, detail: checked.detail });
      }
    };

    if (isDesktopHostSupported()) {
      void takePendingDeepLink().then((uri) => {
        if (uri) handleIncomingDeepLink(uri);
      });
      void listenDeepLinkReceived((uri) => {
        handleIncomingDeepLink(uri);
      }).then((fn) => {
        unlistenDeepLink = fn;
      });
      void listenHostFocusApproval((sid) => {
        setFocusApprovalSessionId(sid);
        setHostTabSignal((n) => n + 1);
      }).then((fn) => {
        unlistenFocusApproval = fn;
      });

      void listenHostStatus((snap) => {
        setHostStatus(snap);
      }).then((fn) => {
        unlistenHost = fn;
      });

      void listenHostApprovalRequested((pending) => {
        if (pending.length > 0) {
          setFocusApprovalSessionId(pending[pending.length - 1].sessionId);
          setHostTabSignal((n) => n + 1);
          showToast(
            `🔔 收到来自「${pending[pending.length - 1].clientName}」的远程连接请求，请确认授权`,
            4500
          );
        }
      }).then((fn) => {
        unlistenApproval = fn;
      });

      void listenHostEmergencyStopped(() => {
        showToast("🛑 已通过快捷键 Ctrl+Alt+Shift+X 紧急断开全部远程连接", 4000);
      }).then((fn) => {
        unlistenEmergency = fn;
      });

      void Promise.all([getHostConfig(), getHostStatus()])
        .then(([loadedCfg, loadedStatus]) => {
          const merged: HostUiConfig = {
            ...loadedCfg,
            serverUrl:
              loadedCfg.serverUrl ||
              CLOUD_PRESET?.serverUrl ||
              profileRef.current.serverUrl ||
              "wss://127.0.0.1:9443",
            serverToken:
              loadedCfg.serverToken ||
              CLOUD_PRESET?.serverToken ||
              profileRef.current.serverToken ||
              "",
            certFingerprint:
              loadedCfg.certFingerprint ||
              CLOUD_PRESET?.certFingerprint ||
              profileRef.current.certFingerprint ||
              "",
            insecureTls: loadedCfg.serverUrl
              ? loadedCfg.insecureTls
              : CLOUD_PRESET
                ? Boolean(CLOUD_PRESET.insecureTls)
                : false,
            requireApproval: loadedCfg.requireApproval ?? true,
            multiControllerCollab: loadedCfg.multiControllerCollab ?? false,
            resumeWindowSecs: loadedCfg.resumeWindowSecs ?? 240,
          };
          setHostConfig(merged);
          setHostStatus(loadedStatus);

          if (
            merged.autoStart &&
            loadedStatus.hostBinaryFound &&
            !loadedStatus.running &&
            !loadedStatus.elevatedServiceRunning
          ) {
            void startLocalHost(merged)
              .then((snap) => setHostStatus(snap))
              .catch((err) => {
                setHostError(err instanceof Error ? err.message : String(err));
              });
          }
        })
        .catch(() => {});
    }

    return () => {
      clearRecoveryTimers();
      window.__onLiteDeskProfilePush = undefined;
      if (unlistenHost) unlistenHost();
      if (unlistenApproval) unlistenApproval();
      if (unlistenFocusApproval) unlistenFocusApproval();
      if (unlistenEmergency) unlistenEmergency();
      if (unlistenDeepLink) unlistenDeepLink();
      void sessionRef.current?.disconnect("unmount");
    };
  }, []);

  const handleCopyText = async (text: string, label: string) => {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      showToast(`已复制：${label}`);
    } catch {
      showToast("复制失败，请手动选中复制");
    }
  };

  // ---- Host Config & Action Handlers ----
  const handleSaveHostConfigOnly = async (nextCfg: HostUiConfig) => {
    setHostBusy(true);
    setHostError("");
    try {
      const saved = await saveHostConfig(nextCfg);
      setHostConfig(saved);
      showToast("已保存本机配置");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    } finally {
      setHostBusy(false);
    }
  };

  const handleStartOrRestartHost = async (nextCfg: HostUiConfig) => {
    setHostBusy(true);
    setHostError("");
    try {
      const snap = await startLocalHost(nextCfg);
      setHostConfig(nextCfg);
      setHostStatus(snap);
      showToast(
        nextCfg.requireApproval
          ? "已开启共享本机（连接前需本机确认授权）"
          : "已开启共享本机（免审批无人值守模式）"
      );
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    } finally {
      setHostBusy(false);
    }
  };

  const handleStopHost = async () => {
    setHostBusy(true);
    setHostError("");
    try {
      const snap = await stopLocalHost();
      setHostStatus(snap);
      showToast("已停止共享本机");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    } finally {
      setHostBusy(false);
    }
  };

  const handleGenerateHostPassword = async (): Promise<string> => {
    try {
      const pwd = await generateHostPassword();
      showToast("已生成新的随机访问密码");
      return pwd;
    } catch {
      return "";
    }
  };

  const handleSetHostInputPolicy = async (
    disableMouse: boolean,
    disableKeyboard: boolean,
    allowMultiClient: boolean,
    maxClients: number,
    requireApproval?: boolean,
    multiControllerCollab?: boolean,
    resumeWindowSecs?: number
  ) => {
    const prevMouse = hostStatus
      ? hostStatus.disableRemoteMouse
      : hostConfig.disableRemoteMouse;
    const prevKeyboard = hostStatus
      ? hostStatus.disableRemoteKeyboard
      : hostConfig.disableRemoteKeyboard;
    const prevMulti = hostStatus
      ? hostStatus.allowMultiClient
      : hostConfig.allowMultiClient;
    const prevMax = hostStatus ? hostStatus.maxClients : hostConfig.maxClients;
    const prevAppr = hostStatus
      ? hostStatus.requireApproval
      : hostConfig.requireApproval;
    const prevCollab = hostStatus
      ? hostStatus.multiControllerCollab
      : hostConfig.multiControllerCollab;
    const prevResume =
      hostStatus?.resumeWindowSecs ?? hostConfig.resumeWindowSecs ?? 240;

    const effAppr = requireApproval ?? prevAppr;
    const effCollab = multiControllerCollab ?? prevCollab;
    const effResume = Math.max(
      60,
      Math.min(300, resumeWindowSecs ?? prevResume)
    );

    const multiChanged =
      prevMulti !== allowMultiClient || prevMax !== maxClients;
    const inputChanged =
      prevMouse !== disableMouse || prevKeyboard !== disableKeyboard;
    const authChanged =
      prevAppr !== effAppr ||
      prevCollab !== effCollab ||
      prevResume !== effResume;
    if (!multiChanged && !inputChanged && !authChanged) {
      return;
    }

    setHostError("");
    try {
      const snap = await setHostInputPolicy(
        disableMouse,
        disableKeyboard,
        allowMultiClient,
        maxClients,
        effAppr,
        effCollab,
        effResume
      );
      setHostStatus(snap);
      setHostConfig((prev) => ({
        ...prev,
        disableRemoteMouse: disableMouse,
        disableRemoteKeyboard: disableKeyboard,
        allowMultiClient,
        maxClients,
        requireApproval: effAppr,
        multiControllerCollab: effCollab,
        resumeWindowSecs: effResume,
      }));
      if (prevAppr !== effAppr) {
        showToast(
          effAppr
            ? "已开启「连接前需本机确认」"
            : "已切换为「免审批模式」（按可信设备各自权限边界生效）"
        );
      } else if (prevCollab !== effCollab) {
        showToast(
          effCollab
            ? "已开启多控制者协作模式"
            : "已恢复默认「1 控制者 + 多人仅查看」"
        );
      } else if (prevResume !== effResume) {
        showToast(`已设置断线自动恢复窗口为 ${Math.round(effResume / 60)} 分钟`);
      } else if (multiChanged) {
        showToast(
          allowMultiClient
            ? `已允许多端同时接入（最多 ${maxClients} 台）`
            : "已切换为仅允许单台设备连接"
        );
      } else if (inputChanged) {
        if (disableMouse && disableKeyboard) {
          showToast("已禁用远程鼠标与键盘（仅观看）");
        } else if (disableMouse) {
          showToast("已禁用远程鼠标");
        } else if (disableKeyboard) {
          showToast("已禁用远程键盘");
        } else {
          showToast("已解除禁用，恢复远程鼠键控制");
        }
      }
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleApproveHostSession = async (
    sessionId: string,
    role: SessionRole,
    permissions: SessionPermissions,
    trustDevice: boolean,
    unattendedAllowed = false
  ) => {
    try {
      const snap = await approveHostSession(
        sessionId,
        role,
        permissions,
        trustDevice,
        unattendedAllowed
      );
      setHostStatus(snap);
      showToast(
        trustDevice
          ? role === "controller"
            ? unattendedAllowed
              ? "已允许控制并将对方设为无人值守可信设备"
              : "已允许控制并将对方加入可信设备（绑定当前权限）"
            : "已允许仅查看并将对方加入仅查看可信设备"
          : role === "controller"
            ? "已允许对方控制本机"
            : "已允许对方仅查看画面"
      );
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRejectHostSession = async (sessionId: string) => {
    try {
      const snap = await rejectHostSession(sessionId, "host_rejected");
      setHostStatus(snap);
      showToast("已拒绝该连接请求");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleUpdateHostSessionPermissions = async (
    sessionId: string,
    role: SessionRole,
    permissions: SessionPermissions
  ) => {
    try {
      const snap = await updateHostSessionPermissions(
        sessionId,
        role,
        permissions
      );
      setHostStatus(snap);
      showToast(
        role === "controller" ? "已将该设备设为控制者" : "已调整为仅查看"
      );
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleDenyHostControlRequest = async (sessionId: string) => {
    try {
      const snap = await denyHostControlRequest(sessionId);
      setHostStatus(snap);
      showToast("已忽略控制权申请");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleKickHostSession = async (sessionId: string) => {
    try {
      const snap = await kickHostSession(sessionId);
      setHostStatus(snap);
      showToast("已断开该设备连接");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleKickAllHostSessions = async () => {
    try {
      const snap = await kickAllHostSessions();
      setHostStatus(snap);
      showToast("🛑 已结束全部远程连接");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleSetHostInputPaused = async (paused: boolean) => {
    try {
      const snap = await setHostInputPaused(paused);
      setHostStatus(snap);
      showToast(
        paused
          ? "⏸ 已暂停全部远程输入（画面保持连接）"
          : "▶ 已恢复远程输入"
      );
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCreateHostInvite = async (
    label: string,
    role: SessionRole,
    permissions: SessionPermissions,
    ttlSecs: number,
    singleUse: boolean
  ) => {
    try {
      const snap = await createHostInvite(
        label,
        role,
        permissions,
        ttlSecs,
        singleUse
      );
      setHostStatus(snap);
      showToast("🎟 已生成临时邀请二维码与链接");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRevokeHostInvite = async (inviteId: string) => {
    try {
      const snap = await revokeHostInvite(inviteId);
      setHostStatus(snap);
      showToast("已撤销该临时邀请");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleTrustActiveHostSession = async (sessionId: string) => {
    try {
      const snap = await trustActiveHostSession(sessionId);
      setHostStatus(snap);
      showToast("🔑 已将对方设备加入本机可信列表");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRenameTrustedDevice = async (deviceKeyId: string, name: string) => {
    try {
      const snap = await renameTrustedDevice(deviceKeyId, name);
      setHostStatus(snap);
      showToast(`已重命名可信设备为「${name}」`);
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleUpdateTrustedDevicePolicy = async (
    deviceKeyId: string,
    role: SessionRole,
    permissions: SessionPermissions,
    unattendedAllowed: boolean
  ) => {
    try {
      const snap = await updateTrustedDevicePolicy(
        deviceKeyId,
        role,
        permissions,
        unattendedAllowed
      );
      setHostStatus(snap);
      showToast("已更新该可信设备的权限边界");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRemoveTrustedDevice = async (deviceKeyId: string) => {
    try {
      const snap = await removeTrustedDevice(deviceKeyId);
      setHostStatus(snap);
      showToast("已移除该可信设备（旧信任立即失效）");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleUpdateHostFileScope = async (
    receiveDir: string,
    sharedPaths: string[]
  ) => {
    try {
      const snap = await updateHostFileScope(receiveDir, sharedPaths);
      setHostStatus(snap);
      showToast("📁 已更新本机文件传输授权范围");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleClearHostSessionHistory = async () => {
    try {
      const snap = await clearHostSessionHistory();
      setHostStatus(snap);
      showToast("已清空本机被控访问记录");
    } catch (err) {
      setHostError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleClearClientHistory = () => {
    setClientHistory(clearClientSessionHistory());
    showToast("已清空本机连接历史记录");
  };

  // ---- Preset & Invite Client Handlers ----
  const handleSelectPreset = (presetId: string) => {
    const target = presets.find((p) => p.id === presetId);
    if (!target) return;
    setActivePresetId(target.id);
    saveComputerPresets(presets, target.id);
    const nextProfile = profileFromPreset(target, profileRef.current, CLOUD_PRESET);
    setProfile(nextProfile);
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(nextProfile));
    } catch {
      // Ignore
    }
    showToast(`已选中电脑：${target.name}`);
  };

  const handleSavePreset = (saved: ComputerPreset, isNew: boolean) => {
    const nextList = isNew
      ? [saved, ...presets]
      : presets.map((p) => (p.id === saved.id ? saved : p));
    setPresets(nextList);
    setActivePresetId(saved.id);
    saveComputerPresets(nextList, saved.id);
    const nextProfile = profileFromPreset(saved, profileRef.current, CLOUD_PRESET);
    setProfile(nextProfile);
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(nextProfile));
    } catch {
      // Ignore
    }
    showToast(isNew ? `已添加电脑：${saved.name}` : `已更新配置：${saved.name}`);
  };

  const handleDeletePreset = (presetId: string) => {
    const removed = presets.find((p) => p.id === presetId);
    const nextList = presets.filter((p) => p.id !== presetId);
    let nextActive = activePresetId;
    if (activePresetId === presetId) {
      nextActive = nextList[0]?.id ?? null;
    }
    setPresets(nextList);
    setActivePresetId(nextActive);
    saveComputerPresets(nextList, nextActive);
    if (nextActive && activePresetId === presetId) {
      const fallback = nextList.find((p) => p.id === nextActive);
      if (fallback) {
        const nextProfile = profileFromPreset(
          fallback,
          profileRef.current,
          CLOUD_PRESET
        );
        setProfile(nextProfile);
      }
    }
    showToast(removed ? `已删除：${removed.name}` : "已删除电脑配置");
  };

  const handleForgetClientTrust = async (hostDeviceId: string) => {
    await deleteTrustedHostCredential(hostDeviceId);
    setTrustedHosts(listClientTrustedHosts());
    showToast(`已清除对 ${hostDeviceId} 的本机信任凭据`);
  };

  const handleConnectPreset = async (preset: ComputerPreset) => {
    setActivePresetId(preset.id);
    saveComputerPresets(presets, preset.id);
    const nextProfile = profileFromPreset(preset, profileRef.current, CLOUD_PRESET);
    const savedTrust = await loadTrustedHostToken(preset.deviceId);
    if (!nextProfile.password.trim() && !savedTrust) {
      setProfile(nextProfile);
      showToast(`「${preset.name}」尚未存密码且未信任，请编辑输入密码或粘贴临时邀请`);
      return;
    }
    setProfile(nextProfile);
    void handleConnect(
      {
        ...nextProfile,
        inviteToken: undefined,
        trustToken: savedTrust ?? undefined,
      },
      false
    );
  };

  const handleConnectInvite = (invite: ParsedInviteLink) => {
    const nextProfile: ConnectionProfile = {
      ...profileRef.current,
      serverUrl:
        invite.serverUrl ||
        CLOUD_PRESET?.serverUrl ||
        profileRef.current.serverUrl,
      deviceId: invite.deviceId,
      presetName: invite.hostName || invite.deviceId,
      password: "",
      inviteToken: invite.inviteToken,
      trustToken: undefined,
      certFingerprint:
        invite.certFingerprint ||
        CLOUD_PRESET?.certFingerprint ||
        profileRef.current.certFingerprint,
      serverToken:
        invite.serverToken ||
        CLOUD_PRESET?.serverToken ||
        profileRef.current.serverToken,
      insecureTls: invite.certFingerprint
        ? false
        : profileRef.current.insecureTls,
    };
    showToast(`🎟 正在通过临时邀请连接「${invite.hostName}」...`);
    void handleConnect(nextProfile, false);
  };

  const enterReapprovalRequired = (reason: string) => {
    clearRecoveryTimers();
    activeResumeRef.current = null;
    const fromInvite = sessionAuthModeRef.current === "invite";
    const norm = reason.toLowerCase();
    const isRevoked = norm.includes("resume_revoked");
    const msg = fromInvite
      ? isRevoked
        ? "原临时邀请会话的恢复凭据已被撤销（不会重复提交已消费的一次性邀请），请让对方重新发送邀请并确认。"
        : "原临时邀请会话的自动恢复窗口已过期（不会重复提交已消费的一次性邀请），请让对方重新发送邀请并确认。"
      : isRevoked
        ? "原会话恢复凭据已失效（对方已停止会话或收紧权限），需要重新向对方发起连接并等待确认。"
        : "原会话自动恢复窗口已过期，无法静默恢复，需要重新发起连接并请对方重新确认。";
    setRecovery({
      status: "reapproval_required",
      attempt: 0,
      maxAttempts: RETRY_DELAYS_SEC.length,
      nextRetrySec: 0,
      message: msg,
      lastReason: reason,
      inviteConsumed: fromInvite,
    });
  };

  // ---- RL-01 & RL-04 Backoff Auto-Recovery Scheduler ----
  const scheduleRecoveryAttempt = (
    nextAttemptIndex: number,
    reason: string,
    gen: number
  ) => {
    clearRecoveryTimers();

    // RL-04 & RL-05: Only auto-retry when a valid short-lived resume token is held!
    const validResume = getValidResumeToken(profileRef.current.deviceId);
    if (!validResume) {
      enterReapprovalRequired("resume_expired");
      return;
    }

    if (nextAttemptIndex >= RETRY_DELAYS_SEC.length) {
      const guide = explainConnectionError(reason);
      setRecovery({
        status: "paused",
        attempt: RETRY_DELAYS_SEC.length,
        maxAttempts: RETRY_DELAYS_SEC.length,
        nextRetrySec: 0,
        message: `自动恢复已暂停：${guide.title}`,
        lastReason: reason,
      });
      return;
    }

    const delaySec = RETRY_DELAYS_SEC[nextAttemptIndex];
    let remaining = delaySec;
    setRecovery({
      status: "retrying",
      attempt: nextAttemptIndex + 1,
      maxAttempts: RETRY_DELAYS_SEC.length,
      nextRetrySec: remaining,
      message: `正在使用原会话恢复凭据自动恢复（第 ${nextAttemptIndex + 1}/${RETRY_DELAYS_SEC.length} 次，${remaining}s 后重试）...`,
      lastReason: reason,
    });

    retryCountdownRef.current = window.setInterval(() => {
      remaining = Math.max(0, remaining - 1);
      setRecovery((prev) =>
        prev.status === "retrying"
          ? {
              ...prev,
              nextRetrySec: remaining,
              message:
                remaining > 0
                  ? `正在使用原会话恢复凭据自动恢复（第 ${prev.attempt}/${prev.maxAttempts} 次，${remaining}s 后重试）...`
                  : `正在执行第 ${prev.attempt}/${prev.maxAttempts} 次原会话自动恢复...`,
            }
          : prev
      );
    }, 1000);

    retryTimerRef.current = window.setTimeout(() => {
      clearRecoveryTimers();
      if (connectGenRef.current !== gen || !inRemoteViewRef.current) return;
      const latestProfile: ConnectionProfile = {
        ...profileRef.current,
        // RL-04 #3: Never re-submit consumed invite code during auto-recovery!
        inviteToken: undefined,
        qualityPreset: streamSettingsRef.current.qualityPreset,
        targetFps: streamSettingsRef.current.targetFps,
        autoAdapt: streamSettingsRef.current.autoAdapt,
        defaultMode: legacyModeFromStream(streamSettingsRef.current),
      };
      void handleConnect(latestProfile, true, nextAttemptIndex + 1);
    }, delaySec * 1000);
  };

  const handleConnect = async (
    nextProfile: ConnectionProfile,
    isRecovery = false,
    recoveryAttemptCount = 0
  ) => {
    clearRecoveryTimers();
    const myGen = connectGenRef.current + 1;
    connectGenRef.current = myGen;

    const resolvedStream = isRecovery
      ? streamSettingsRef.current
      : extractStreamSettings(nextProfile);

    // RL-04 #3: Recovery MUST use the memory-only resume_token and NEVER re-submit invite_token.
    let resolvedResumeToken: string | undefined = undefined;
    if (isRecovery) {
      const validRes = getValidResumeToken(nextProfile.deviceId);
      if (!validRes) {
        enterReapprovalRequired("resume_expired");
        return;
      }
      resolvedResumeToken = validRes;
    } else {
      activeResumeRef.current = null;
    }

    // Automatically attach OS-stored trusted device token if not using an explicit invite or resume
    let resolvedTrustToken = isRecovery ? undefined : nextProfile.trustToken;
    if (!isRecovery && !nextProfile.inviteToken && !resolvedTrustToken && nextProfile.deviceId) {
      const storedTrust = await loadTrustedHostToken(nextProfile.deviceId);
      if (storedTrust) {
        resolvedTrustToken = storedTrust;
      }
    }

    const authMode: "password" | "invite" | "trusted_device" = isRecovery
      ? sessionAuthModeRef.current
      : nextProfile.inviteToken
        ? "invite"
        : resolvedTrustToken
          ? "trusted_device"
          : "password";
    setLastAuthMode(authMode);
    if (!isRecovery) {
      sessionStartedAtRef.current = Date.now();
      sessionHistoryRecordedRef.current = false;
      sessionAuthModeRef.current = authMode;
      setShowFileTransfer(false);
      setActiveFileTaskCount(0);
    }

    const enrichedProfile: ConnectionProfile = {
      ...nextProfile,
      // RL-04 #3: Strip inviteToken on recovery; attach memory-only resumeToken instead.
      inviteToken: isRecovery ? undefined : nextProfile.inviteToken,
      trustToken: resolvedTrustToken,
      resumeToken: resolvedResumeToken,
      clientDeviceId: clientDeviceIdRef.current,
      qualityPreset: resolvedStream.qualityPreset,
      targetFps: resolvedStream.targetFps,
      autoAdapt: resolvedStream.autoAdapt,
      defaultMode: legacyModeFromStream(resolvedStream),
    };

    if (!isRecovery) {
      // Never retain resumeToken in React profile state or localStorage
      setProfile({ ...enrichedProfile, resumeToken: undefined });
      setStreamSettings(resolvedStream);
      // PRIV-01 & PRIV-02: Fresh connection ALWAYS starts with audio & clipboard auto-sync OFF.
      setAudioEnabled(false);
      setClipboardEnabled(false);
      audioEnabledRef.current = false;
      clipboardEnabledRef.current = false;
      setErrorGuide(null);
      setRecovery(INITIAL_RECOVERY);
      setHud(initialHudStats());

      if (!isAndroidHostEnv() && activePresetId && !enrichedProfile.inviteToken) {
        const matched = presets.find(
          (p) =>
            p.id === activePresetId &&
            p.deviceId.trim() === enrichedProfile.deviceId.trim()
        );
        if (matched) {
          const updatedList = presets.map((p) =>
            p.id === matched.id
              ? {
                  ...p,
                  serverUrl: enrichedProfile.serverUrl.trim() || p.serverUrl,
                  password: enrichedProfile.rememberPassword
                    ? enrichedProfile.password
                    : p.password,
                  defaultMode: enrichedProfile.defaultMode,
                  qualityPreset: resolvedStream.qualityPreset,
                  targetFps: resolvedStream.targetFps,
                  autoAdapt: resolvedStream.autoAdapt,
                  lastConnectedAt: Date.now(),
                }
              : p
          );
          setPresets(updatedList);
          saveComputerPresets(updatedList, matched.id);
        }
      }

      if (!enrichedProfile.inviteToken) {
        const toSave: ConnectionProfile = {
          ...enrichedProfile,
          inviteToken: undefined,
          trustToken: undefined,
          resumeToken: undefined,
          password: enrichedProfile.rememberPassword
            ? enrichedProfile.password
            : "",
        };
        try {
          localStorage.setItem(STORAGE_KEY, JSON.stringify(toSave));
        } catch {
          // Ignore
        }
      }
    }

    const prevSession = sessionRef.current;
    sessionRef.current = null;
    if (prevSession) {
      // Use "client_recovering" during recovery so host keeps the short-lived resume token alive.
      await prevSession.disconnect(isRecovery ? "client_recovering" : "reconnect");
    }
    if (connectGenRef.current !== myGen) return;

    const ctrl = new RemoteSessionController({
      onPhaseChange: (nextPhase, text) => {
        if (connectGenRef.current !== myGen) return;
        setPhase(nextPhase);
        setStatusText(text);
        if (nextPhase === "connected") {
          setInRemoteView(true);
          setErrorGuide(null);
          clearRecoveryTimers();
          try {
            localStorage.setItem(ONBOARDING_STORAGE_KEY, "1");
          } catch {}
          if (isRecovery) {
            showToast("原会话已自动恢复（未重复审批）");
          }
          setRecovery(INITIAL_RECOVERY);
        }
      },
      onRemoteStream: (stream) => {
        if (connectGenRef.current !== myGen) return;
        setRemoteStream(stream);
      },
      onHudUpdate: (stats) => {
        if (connectGenRef.current !== myGen) return;
        setHud(stats);
      },
      onPermissionsSync: (role, permissions, _ctrlName, inputPaused) => {
        if (connectGenRef.current !== myGen) return;
        if (!permissions.audio && audioEnabledRef.current) {
          setAudioEnabled(false);
          audioEnabledRef.current = false;
        }
        if (!permissions.clipboard && clipboardEnabledRef.current) {
          setClipboardEnabled(false);
          clipboardEnabledRef.current = false;
        }
        if (inputPaused) {
          showToast("⏸ 被控端已暂停远程输入（画面保持观看）");
        } else if (role === "viewer") {
          showToast("👁 当前为「仅查看」模式，可点击顶部栏申请控制权");
        }
      },
      onTrustGrant: (deviceKeyId, trustToken, hostDeviceId, grantedHostName) => {
        void saveTrustedHostCredential(
          hostDeviceId,
          deviceKeyId,
          trustToken,
          grantedHostName
        ).then((sec) => {
          setTrustedHosts(listClientTrustedHosts());
          showToast(`🔑 对方已信任本机（已存入${sec.label}）`, 3600);
        });
      },
      onResumeGrant: (resumeToken, expiresAtMs, _windowSecs) => {
        if (connectGenRef.current !== myGen) return;
        // Empty token / 0 expiry signals host revoked recovery credential (e.g. permission downgrade).
        if (!resumeToken || expiresAtMs <= 0) {
          activeResumeRef.current = null;
          return;
        }
        activeResumeRef.current = {
          token: resumeToken,
          expiresAtMs,
          deviceId: enrichedProfile.deviceId.trim(),
        };
      },
      onRemoteClipboard: () => {
        showToast("📋 已同步电脑剪贴板");
      },
      onClipboardOnce: () => {
        showToast("📥 已读取电脑剪贴板到本机");
      },
      onHostInfo: (name) => {
        if (connectGenRef.current !== myGen) return;
        setHostName(name);
      },
      onGamepadRumble: (padIndex, largeMotor, smallMotor) => {
        if (connectGenRef.current !== myGen) return;
        gamepadMgrRef.current?.triggerRumble(padIndex, largeMotor, smallMotor);
      },
      onTransientState: (msg) => {
        if (connectGenRef.current !== myGen) return;
        if (msg) {
          setRecovery({
            status: "grace",
            attempt: 0,
            maxAttempts: RETRY_DELAYS_SEC.length,
            nextRetrySec: 0,
            message: msg,
            lastReason: "",
          });
        } else {
          setRecovery((prev) =>
            prev.status === "grace" ? INITIAL_RECOVERY : prev
          );
        }
      },
      onInterrupted: (reason, terminal) => {
        if (connectGenRef.current !== myGen) return;
        const norm = reason.toLowerCase();

        // If host revoked our trusted device credential, immediately clear local copy too (PRIV-04 #3).
        if (norm.includes("trust_revoked")) {
          void deleteTrustedHostCredential(enrichedProfile.deviceId).then(() => {
            setTrustedHosts(listClientTrustedHosts());
          });
        }

        // RL-05: Distinguish resume_expired / resume_revoked from network errors and consumed invites.
        if (norm.includes("resume_expired") || norm.includes("resume_revoked")) {
          activeResumeRef.current = null;
          if (inRemoteViewRef.current) {
            void ctrl.disconnect("recover_teardown");
            enterReapprovalRequired(reason);
            return;
          }
        }

        const guide = explainConnectionError(reason);

        if (inRemoteViewRef.current && !terminal) {
          if (getValidResumeToken(enrichedProfile.deviceId)) {
            void ctrl.disconnect("client_recovering");
            scheduleRecoveryAttempt(recoveryAttemptCount, reason, myGen);
          } else {
            void ctrl.disconnect("recover_teardown");
            enterReapprovalRequired("resume_expired");
          }
          return;
        }

        // Terminal disconnect: always wipe in-memory resume token and stop retries (RL-05 #4).
        activeResumeRef.current = null;
        clearRecoveryTimers();
        finalizeClientHistoryOnce(reason, guide.title);
        setRecovery(INITIAL_RECOVERY);
        setShowFileTransfer(false);
        setInRemoteView(false);
        setRemoteStream(null);
        setPhase("error");
        setStatusText(guide.title);
        setErrorGuide(guide);
      },
    });

    fileUnsubRef.current?.();
    fileUnsubRef.current = ctrl.getFileTransferClient().subscribe((fSnap) => {
      const activeCnt = fSnap.tasks.filter(
        (t) =>
          t.status === "queued" ||
          t.status === "transferring" ||
          t.status === "paused" ||
          t.status === "conflict"
      ).length;
      setActiveFileTaskCount(activeCnt);
    });

    sessionRef.current = ctrl;

    const initialPrefs = isRecovery
      ? {
          audioEnabled: audioEnabledRef.current,
          clipboardAutoSync: clipboardEnabledRef.current,
        }
      : { audioEnabled: false, clipboardAutoSync: false };

    await ctrl.connect(enrichedProfile, initialPrefs).catch(() => {});
  };

  const handleManualRetryNow = () => {
    clearRecoveryTimers();
    if (!getValidResumeToken(profileRef.current.deviceId)) {
      enterReapprovalRequired("resume_expired");
      return;
    }
    const latestProfile: ConnectionProfile = {
      ...profileRef.current,
      inviteToken: undefined,
      qualityPreset: streamSettings.qualityPreset,
      targetFps: streamSettings.targetFps,
      autoAdapt: streamSettings.autoAdapt,
      defaultMode: legacyModeFromStream(streamSettings),
    };
    setRecovery({
      status: "retrying",
      attempt: 1,
      maxAttempts: RETRY_DELAYS_SEC.length,
      nextRetrySec: 0,
      message: "正在立即尝试恢复原会话...",
      lastReason: "",
    });
    void handleConnect(latestProfile, true, 0);
  };

  /** RL-05 #2 & #3: Explicitly start a fresh approval request (clearing expired resume & stale invites). */
  const handleReRequestApproval = async () => {
    clearRecoveryTimers();
    activeResumeRef.current = null;
    if (sessionAuthModeRef.current === "invite") {
      await handleDisconnect();
      showToast("请向对方获取新的临时邀请后再连接", 3200);
      return;
    }
    setInRemoteView(false);
    setRemoteStream(null);
    setRecovery(INITIAL_RECOVERY);
    const freshProfile: ConnectionProfile = {
      ...profileRef.current,
      inviteToken: undefined,
      resumeToken: undefined,
      qualityPreset: streamSettings.qualityPreset,
      targetFps: streamSettings.targetFps,
      autoAdapt: streamSettings.autoAdapt,
      defaultMode: legacyModeFromStream(streamSettings),
    };
    showToast("🔔 正在重新发起连接请求，请对方确认授权");
    await handleConnect(freshProfile, false, 0);
  };

  const handleStopRecovery = () => {
    clearRecoveryTimers();
    connectGenRef.current += 1;
    setRecovery((prev) => ({
      ...prev,
      status: "paused",
      nextRetrySec: 0,
      message: "已停止自动重试，可点击「重新连接」或返回主页",
    }));
  };

  const handleReconnect = async () => {
    if (getValidResumeToken(profileRef.current.deviceId)) {
      showToast("正在使用原会话恢复凭据重连...");
      const latestProfile: ConnectionProfile = {
        ...profileRef.current,
        inviteToken: undefined,
        qualityPreset: streamSettings.qualityPreset,
        targetFps: streamSettings.targetFps,
        autoAdapt: streamSettings.autoAdapt,
        defaultMode: legacyModeFromStream(streamSettings),
      };
      await handleConnect(latestProfile, true, 0);
      return;
    }
    if (sessionAuthModeRef.current === "invite") {
      enterReapprovalRequired("resume_expired");
      return;
    }
    await handleReRequestApproval();
  };

  const handleCancelConnecting = async () => {
    clearRecoveryTimers();
    activeResumeRef.current = null;
    connectGenRef.current += 1;
    const cur = sessionRef.current;
    sessionRef.current = null;
    if (cur) {
      await cur.disconnect("user_disconnect");
    }
    setPhase("idle");
    setStatusText("");
    setErrorGuide(null);
    setInRemoteView(false);
    setRemoteStream(null);
    setRecovery(INITIAL_RECOVERY);
  };

  const handleDisconnect = async () => {
    clearRecoveryTimers();
    activeResumeRef.current = null;
    connectGenRef.current += 1;
    if (fullscreen) {
      await setNativeFullscreen(false);
      setFullscreen(false);
    }
    const cur = sessionRef.current;
    sessionRef.current = null;
    fileUnsubRef.current?.();
    fileUnsubRef.current = null;
    finalizeClientHistoryOnce("user_disconnected", null);
    if (cur) {
      await cur.disconnect("user_disconnect");
    }
    setRemoteStream(null);
    setInRemoteView(false);
    setShowDiagnostics(false);
    setShowFileTransfer(false);
    setActiveFileTaskCount(0);
    setRecovery(INITIAL_RECOVERY);
    setPhase("idle");
    setStatusText("");
    setErrorGuide(null);
  };

  const handleToggleAudio = () => {
    if (!hud.permissions.audio) {
      showToast("被控端未授予本次会话的桌面声音权限");
      return;
    }
    const next = !audioEnabled;
    setAudioEnabled(next);
    sessionRef.current?.setAudioEnabled(next);
    showToast(next ? "🔊 桌面声音已开启" : "🔇 桌面声音已关闭");
  };

  const handleToggleClipboardAutoSync = () => {
    if (!hud.permissions.clipboard) {
      showToast("被控端未授予本次会话的剪贴板权限");
      return;
    }
    const next = !clipboardEnabled;
    setClipboardEnabled(next);
    sessionRef.current?.setClipboardAutoSync(next);
    showToast(
      next
        ? "📋 本次会话剪贴板自动同步已开启（重连/新连接不会静默开启）"
        : "📋 剪贴板自动同步已关闭"
    );
  };

  const handleSendLocalClipboardOnce = async () => {
    if (!hud.permissions.clipboard) {
      showToast("被控端未授予本次会话的剪贴板权限");
      return;
    }
    try {
      const text = await navigator.clipboard.readText();
      if (text) {
        sessionRef.current?.sendClipboardOnce(text);
        showToast("📤 已发送本机剪贴板到电脑（单次）");
      } else {
        showToast("本机剪贴板为空");
      }
    } catch {
      showToast("无法自动读取剪贴板，请使用键盘栏中文输入");
    }
  };

  const handleReadRemoteClipboardOnce = () => {
    if (!hud.permissions.clipboard) {
      showToast("被控端未授予本次会话的剪贴板权限");
      return;
    }
    sessionRef.current?.requestClipboardRead();
    showToast("正在读取对方电脑剪贴板...");
  };

  const handleRequestControl = () => {
    sessionRef.current?.requestControl();
    showToast("✋ 已向对方电脑发送控制权申请，请等待确认");
  };

  const handleSelectTouchMode = (nextMode: TouchInputMode) => {
    if (nextMode === touchMode) return;
    // MOB-03 #3: Release all keys & mouse buttons cleanly when switching touch mode.
    sessionRef.current?.releaseAllKeys();
    sessionRef.current?.sendMouseButton("left", false);
    sessionRef.current?.sendMouseButton("right", false);
    setPanMode(false);
    setTouchMode(nextMode);
    showToast(
      nextMode === "touchpad"
        ? "已切换到「触控板模式」"
        : "已切换到「直触屏模式」"
    );
  };

  const handleUpdateGameSettings = (next: GameModeSettings) => {
    setGameSettings(next);
    saveGameModeSettings(next);
  };

  const handleToggleGameMode = () => {
    setGameModeEnabled((prev) => {
      const next = !prev;
      sessionRef.current?.releaseAllKeys();
      sessionRef.current?.sendMouseButton("left", false);
      sessionRef.current?.sendMouseButton("right", false);
      if (next) {
        setShowKeybar(false);
        setZoomScale(1.0);
        setPanMode(false);
        if (platform !== "android") {
          showToast(
            "🎮 已进入 PC 游戏模式：点击画面锁定鼠标防划出（360°视角），按 Ctrl+Alt 释放鼠标",
            3600
          );
        } else {
          showToast("🎮 已进入游戏模式（WASD 摇杆 + 技能按键 + 物理手柄）");
        }
      } else {
        showToast(
          platform !== "android"
            ? "已退出 PC 游戏模式，恢复本机鼠标自由移动"
            : "已退出游戏模式，恢复常规触控操作"
        );
      }
      return next;
    });
  };

  // Universal physical gamepad lifecycle (Xbox / PS / Switch / OTG / Bluetooth)
  useEffect(() => {
    if (!inRemoteView || !sessionRef.current) {
      gamepadMgrRef.current?.stop();
      gamepadMgrRef.current = null;
      return;
    }
    const mgr = new UniversalGamepadManager(
      {
        sendGamepadState: (gp, reliable) =>
          sessionRef.current?.sendGamepadState(gp, reliable),
        sendKey: (code, pressed) => sessionRef.current?.sendKey(code, pressed),
        sendMouseButton: (btn, pressed) =>
          sessionRef.current?.sendMouseButton(btn, pressed),
        sendMouseMoveRel: (dx, dy) =>
          sessionRef.current?.sendMouseMoveRel(dx, dy),
      },
      (pads) => {
        setConnectedGamepads(pads);
      }
    );
    gamepadMgrRef.current = mgr;
    mgr.start();
    return () => {
      mgr.stop();
      gamepadMgrRef.current = null;
    };
  }, [inRemoteView]);

  useEffect(() => {
    const canGamepad =
      inRemoteView &&
      !hud.inputPaused &&
      hud.role === "controller" &&
      hud.permissions.mouse &&
      hud.permissions.keyboard &&
      !hud.remoteMouseDisabled &&
      !hud.remoteKeyboardDisabled &&
      (hud.hostOs || "windows").toLowerCase() !== "android";
    gamepadMgrRef.current?.configure({
      enabled: canGamepad,
      outputMode: gameSettings.gamepadOutputMode,
      hostHasVigem: Boolean(hud.gamepadVigemAvailable),
      deadzone: gameSettings.gamepadDeadzone,
      lookSensitivity: gameSettings.gamepadLookSensitivity,
      autoSprint: gameSettings.autoSprintOuterRing,
      rumbleEnabled: gameSettings.gamepadRumbleEnabled,
    });
  }, [inRemoteView, hud, gameSettings]);

  const handleToggleFullscreen = async () => {
    const next = !fullscreen;
    setFullscreen(next);
    await setNativeFullscreen(next);
  };

  const applyStreamSettings = (next: StreamSettings, toastText: string) => {
    setStreamSettings(next);
    setProfile((prev) => ({
      ...prev,
      qualityPreset: next.qualityPreset,
      targetFps: next.targetFps,
      autoAdapt: next.autoAdapt,
      defaultMode: legacyModeFromStream(next),
    }));
    sessionRef.current?.setStreamSettings(next);
    showToast(toastText);
  };

  const handleChangeQualityPreset = (preset: QualityPreset) => {
    const next: StreamSettings = { ...streamSettings, qualityPreset: preset };
    applyStreamSettings(next, `画质已切换：${getQualityMeta(preset).label}`);
  };

  const handleChangeTargetFps = (fps: FpsPreset) => {
    const next: StreamSettings = { ...streamSettings, targetFps: fps };
    applyStreamSettings(next, `帧率已切换：${fps} 帧`);
  };

  const handleToggleAutoAdapt = () => {
    const next: StreamSettings = {
      ...streamSettings,
      autoAdapt: !streamSettings.autoAdapt,
    };
    applyStreamSettings(
      next,
      next.autoAdapt
        ? "已开启自动调节（弱网时优先保持低延迟）"
        : "已关闭自动调节（锁定当前画质与帧率）"
    );
  };

  const diagContext: DiagnosticContext = {
    platform,
    appVersion: pcUpdate.currentVersion || "3.3.0",
    phase,
    deviceId: profile.deviceId,
    serverHost: extractServerHostLabel(profile.serverUrl),
    authMode: lastAuthMode,
    errorGuide,
    hud: inRemoteView ? hud : null,
    qualityTier: hud.qualityTier ?? "measuring",
  };

  if (!inRemoteView || !sessionRef.current) {
    return (
      <>
        <ConnectScreen
          platform={platform}
          initialProfile={profile}
          cloudPreset={CLOUD_PRESET}
          presets={presets}
          activePresetId={activePresetId}
          trustedHosts={trustedHosts}
          clientHistory={clientHistory}
          storageSecurity={storageSecurity}
          phase={phase}
          statusText={statusText}
          errorGuide={errorGuide}
          hostTabSignal={hostTabSignal}
          focusApprovalSessionId={focusApprovalSessionId}
          incomingInvite={pendingDeepLinkInvite}
          incomingInviteError={deepLinkError}
          onClearIncomingInvite={() => {
            setPendingDeepLinkInvite(null);
            setDeepLinkError(null);
          }}
          pcUpdate={pcUpdate}
          hostSupported={isDesktopHostSupported()}
          hostConfig={hostConfig}
          hostStatus={hostStatus}
          hostBusy={hostBusy}
          hostError={hostError}
          onSelectPreset={handleSelectPreset}
          onConnectPreset={(p) => void handleConnectPreset(p)}
          onConnectInvite={handleConnectInvite}
          onForgetClientTrust={(id) => void handleForgetClientTrust(id)}
          onSavePreset={handleSavePreset}
          onDeletePreset={handleDeletePreset}
          onStartOrRestartHost={(c) => void handleStartOrRestartHost(c)}
          onSaveHostConfig={(c) => void handleSaveHostConfigOnly(c)}
          onStopHost={() => void handleStopHost()}
          onSetHostInputPolicy={(m, k, multi, maxC, appr, collab, resWin) =>
            void handleSetHostInputPolicy(m, k, multi, maxC, appr, collab, resWin)
          }
          onApproveHostSession={(sid, role, perms, trust, unattended) =>
            void handleApproveHostSession(sid, role, perms, trust, unattended)
          }
          onRejectHostSession={(sid) => void handleRejectHostSession(sid)}
          onUpdateHostSessionPermissions={(sid, role, perms) =>
            void handleUpdateHostSessionPermissions(sid, role, perms)
          }
          onDenyHostControlRequest={(sid) =>
            void handleDenyHostControlRequest(sid)
          }
          onKickHostSession={(sid) => void handleKickHostSession(sid)}
          onKickAllHostSessions={() => void handleKickAllHostSessions()}
          onSetHostInputPaused={(paused) => void handleSetHostInputPaused(paused)}
          onCreateHostInvite={(label, role, perms, ttl, single) =>
            void handleCreateHostInvite(label, role, perms, ttl, single)
          }
          onRevokeHostInvite={(id) => void handleRevokeHostInvite(id)}
          onTrustActiveHostSession={(sid) =>
            void handleTrustActiveHostSession(sid)
          }
          onRenameTrustedDevice={(id, name) =>
            void handleRenameTrustedDevice(id, name)
          }
          onUpdateTrustedDevicePolicy={(id, role, perms, unattended) =>
            void handleUpdateTrustedDevicePolicy(id, role, perms, unattended)
          }
          onRemoveTrustedDevice={(id) => void handleRemoveTrustedDevice(id)}
          onUpdateHostFileScope={(dir, paths) =>
            void handleUpdateHostFileScope(dir, paths)
          }
          onClearHostSessionHistory={() => void handleClearHostSessionHistory()}
          onClearClientHistory={handleClearClientHistory}
          onGenerateHostPassword={handleGenerateHostPassword}
          onCopyText={(text, label) => void handleCopyText(text, label)}
          onNotify={(msg) => showToast(msg)}
          onCheckUpdate={(p) => void handleCheckPcUpdate(p, false)}
          onDownloadAndInstallUpdate={(p) =>
            void handleDownloadAndInstallPcUpdate(p)
          }
          onOpenDiagnostics={() => setShowDiagnostics(true)}
          onCancelConnecting={() => void handleCancelConnecting()}
          onConnect={(p) => void handleConnect(p, false)}
        />
        {showDiagnostics && (
          <DiagnosticsModal
            context={diagContext}
            onClose={() => setShowDiagnostics(false)}
            onCopyReport={(text) => void handleCopyText(text, "脱敏诊断报告")}
            onRetry={() => void handleConnect(profile, false)}
          />
        )}
        {toast && <div className="toast">{toast}</div>}
      </>
    );
  }

  const session = sessionRef.current;
  const isDesktop = platform !== "android";
  const isViewOnly =
    hud.role === "viewer" && !hud.permissions.mouse && !hud.permissions.keyboard;
  const canControlMouse = hud.permissions.mouse && !hud.remoteMouseDisabled;
  const canControlKeyboard =
    hud.permissions.keyboard && !hud.remoteKeyboardDisabled;

  return (
    <div className="remote-shell">
      <RemoteViewport
        stream={remoteStream}
        session={session}
        isDesktop={isDesktop}
        gameModeEnabled={gameModeEnabled}
        clipboardEnabled={clipboardEnabled}
        canClipboard={hud.permissions.clipboard}
        canControlMouse={canControlMouse}
        canControlKeyboard={canControlKeyboard}
        inputPaused={hud.inputPaused}
        isViewOnly={isViewOnly}
        touchMode={touchMode}
        zoomScale={zoomScale}
        panMode={panMode}
        audioEnabled={audioEnabled}
        onZoomScaleChange={setZoomScale}
        onPanModeChange={setPanMode}
        onToggleFullscreen={() => void handleToggleFullscreen()}
        onExitGameMode={() => setGameModeEnabled(false)}
        onNotify={(msg) => showToast(msg, 2800)}
      />

      {recovery.status !== "none" && (
        <div
          className={`recovery-banner ${recovery.status}`}
          onPointerDown={(e) => e.stopPropagation()}
          onTouchStart={(e) => e.stopPropagation()}
        >
          <span className="recovery-banner-text">
            {recovery.status === "reapproval_required"
              ? "🔔 "
              : recovery.status === "paused"
                ? "⏸ "
                : "🔄 "}
            {recovery.message}
          </span>
          <div className="recovery-banner-actions">
            {recovery.status === "retrying" && (
              <>
                <button
                  type="button"
                  className="tb-btn connect-chip"
                  onClick={handleManualRetryNow}
                >
                  立即重试
                </button>
                <button
                  type="button"
                  className="tb-btn"
                  onClick={handleStopRecovery}
                >
                  停止重试
                </button>
              </>
            )}
            {recovery.status === "paused" && (
              <>
                <button
                  type="button"
                  className="tb-btn connect-chip"
                  onClick={handleManualRetryNow}
                >
                  重新恢复
                </button>
                <button
                  type="button"
                  className="tb-btn"
                  onClick={() => void handleDisconnect()}
                >
                  返回主页
                </button>
              </>
            )}
            {recovery.status === "reapproval_required" && (
              <>
                <button
                  type="button"
                  className="tb-btn connect-chip"
                  onClick={() => void handleReRequestApproval()}
                >
                  {recovery.inviteConsumed ? "返回粘贴新邀请" : "重新请求对方确认"}
                </button>
                <button
                  type="button"
                  className="tb-btn"
                  onClick={() => void handleDisconnect()}
                >
                  返回主页
                </button>
              </>
            )}
          </div>
        </div>
      )}

      <FloatingToolbar
        platform={platform}
        hostName={hostName}
        hud={hud}
        streamSettings={streamSettings}
        audioEnabled={audioEnabled}
        clipboardEnabled={clipboardEnabled}
        touchMode={touchMode}
        zoomScale={zoomScale}
        panMode={panMode}
        showKeybar={showKeybar}
        fullscreen={fullscreen}
        onChangeQualityPreset={handleChangeQualityPreset}
        onChangeTargetFps={handleChangeTargetFps}
        onToggleAutoAdapt={handleToggleAutoAdapt}
        onReconnect={() => void handleReconnect()}
        onToggleAudio={handleToggleAudio}
        onToggleClipboard={handleToggleClipboardAutoSync}
        onSendLocalClipboard={() => void handleSendLocalClipboardOnce()}
        onReadRemoteClipboard={handleReadRemoteClipboardOnce}
        onRequestControl={handleRequestControl}
        onOpenFileTransfer={() => setShowFileTransfer(true)}
        activeFileTaskCount={activeFileTaskCount}
        onOpenDiagnostics={() => setShowDiagnostics(true)}
        onSelectTouchMode={handleSelectTouchMode}
        onToggleZoom={() => {
          if (zoomScale > 1.01) {
            setZoomScale(1.0);
            setPanMode(false);
          } else {
            setZoomScale(2.0);
            setPanMode(true);
            showToast("已放大 2x：单指可拖屏，双指可缩放/拖动");
          }
        }}
        onTogglePanMode={() => setPanMode((p) => !p)}
        onToggleKeybar={() => setShowKeybar((k) => !k)}
        gameModeEnabled={gameModeEnabled}
        connectedGamepadCount={connectedGamepads.length}
        onToggleGameMode={handleToggleGameMode}
        onAndroidAction={(act: AndroidNavAction) => {
          session.sendAndroidAction(act);
        }}
        onToggleFullscreen={() => void handleToggleFullscreen()}
        onToggleOrientation={
          isAndroidHostEnv() ? () => toggleAndroidOrientation() : undefined
        }
        onSpecialCombo={(c: SpecialCombo) => {
          if (
            !hud.permissions.admin &&
            (c === "task_manager" || c === "lock_screen" || c === "ctrl_alt_del")
          ) {
            showToast("当前会话未授予管理员权限，无法执行系统级操作");
            return;
          }
          session.triggerSpecialCombo(c);
        }}
        pcUpdate={pcUpdate.supported ? pcUpdate : undefined}
        onCheckUpdate={
          pcUpdate.supported
            ? () => {
                if (pcUpdate.phase === "available" || pcUpdate.phase === "ready") {
                  void handleDownloadAndInstallPcUpdate();
                } else {
                  void handleCheckPcUpdate(undefined, false);
                }
              }
            : undefined
        }
        onDisconnect={() => void handleDisconnect()}
      />

      {/* Mobile virtual touch joystick/buttons overlay (Desktop PC uses native Pointer Lock + ClipCursor in RemoteViewport!) */}
      {!isDesktop &&
        gameModeEnabled &&
        !isViewOnly &&
        !hud.inputPaused &&
        (hud.hostOs || "windows").toLowerCase() !== "android" && (
          <GameModeOverlay
            session={session}
            enabled={gameModeEnabled}
            canControlMouse={canControlMouse}
            canControlKeyboard={canControlKeyboard}
            hostHasVigem={Boolean(hud.gamepadVigemAvailable)}
            remoteCursorVisible={hud.remoteCursorVisible ?? null}
            settings={gameSettings}
            connectedGamepads={connectedGamepads}
            onChangeSettings={handleUpdateGameSettings}
            onExitGameMode={() => setGameModeEnabled(false)}
            onNotify={(msg) => showToast(msg, 2200)}
          />
        )}

      {(hud.hostOs || "").toLowerCase() === "android" &&
        !isViewOnly &&
        !hud.inputPaused &&
        canControlMouse && (
          <div
            className="android-nav-dock"
            onPointerDown={(e) => e.stopPropagation()}
            onTouchStart={(e) => e.stopPropagation()}
          >
            <button
              type="button"
              className="tb-btn"
              onClick={() => session.sendAndroidAction("back")}
            >
              ◀ 返回
            </button>
            <button
              type="button"
              className="tb-btn"
              onClick={() => session.sendAndroidAction("home")}
            >
              ● 主页
            </button>
            <button
              type="button"
              className="tb-btn"
              onClick={() => session.sendAndroidAction("recents")}
            >
              ▢ 多任务
            </button>
            <button
              type="button"
              className="tb-btn"
              onClick={() => session.sendAndroidAction("notifications")}
            >
              🔔 通知
            </button>
            <button
              type="button"
              className="tb-btn"
              onClick={() => session.sendAndroidAction("lock_screen")}
            >
              🔒 锁屏
            </button>
          </div>
        )}

      {showKeybar && !gameModeEnabled && !isViewOnly && !hud.inputPaused && canControlKeyboard && (
        <VirtualKeyBar
          onKey={(code, pressed) => session.sendKey(code, pressed)}
          onText={(text) => session.sendText(text)}
          onRightClick={() => {
            session.sendMouseButton("right", true);
            window.setTimeout(() => session.sendMouseButton("right", false), 30);
          }}
          onNotify={(msg) => showToast(msg, 1800)}
        />
      )}

      {showFileTransfer && (
        <FileTransferModal
          hostName={hostName || profile.deviceId}
          fileAllowed={Boolean(hud.permissions.fileTransfer)}
          client={session.getFileTransferClient()}
          onClose={() => setShowFileTransfer(false)}
        />
      )}

      {showDiagnostics && (
        <DiagnosticsModal
          context={diagContext}
          onClose={() => setShowDiagnostics(false)}
          onCopyReport={(text) => void handleCopyText(text, "脱敏诊断报告")}
          onRetry={() => void handleReconnect()}
        />
      )}

      {toast && <div className="toast">{toast}</div>}
    </div>
  );
};
