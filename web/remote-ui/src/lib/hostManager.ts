import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { SessionPermissions, SessionRole } from "../types/protocol";
import { isAndroidHostEnv, isTauriEnv } from "./signaling";

export interface HostUiConfig {
  serverUrl: string;
  serverToken: string;
  certFingerprint: string;
  insecureTls: boolean;
  deviceId: string;
  password: string;
  autoStart: boolean;
  keepRunningOnExit: boolean;
  disableRemoteMouse: boolean;
  disableRemoteKeyboard: boolean;
  allowMultiClient: boolean;
  maxClients: number;
  requireApproval: boolean;
  multiControllerCollab: boolean;
  resumeWindowSecs?: number;
}

export interface PendingRequestDto {
  sessionId: string;
  clientName: string;
  clientPlatform: string;
  requestedAtMs: number;
  expiresAtMs: number;
  authMethod?: string;
  inviteLabel?: string | null;
  requestedRole?: SessionRole;
  requestedPermissions?: SessionPermissions;
  trustedDeviceId?: string | null;
}

export interface ActiveSessionDto {
  sessionId: string;
  clientName: string;
  clientPlatform: string;
  role: SessionRole;
  permissions: SessionPermissions;
  connectedAtMs: number;
  controlRequested: boolean;
  authMethod?: string;
  trustedDeviceId?: string | null;
}

export interface ActiveInviteDto {
  inviteId: string;
  inviteToken: string;
  label: string;
  role: SessionRole;
  permissions: SessionPermissions;
  createdAtMs: number;
  expiresAtMs: number;
  singleUse: boolean;
  usedCount: number;
}

export interface TrustedDeviceDto {
  deviceKeyId: string;
  name: string;
  clientPlatform: string;
  createdAtMs: number;
  lastUsedAtMs: number;
  allowedRole: SessionRole;
  allowedPermissions: SessionPermissions;
  unattendedAllowed: boolean;
}

export interface HostSharedScopeEntryDto {
  entryId: string;
  path: string;
  isDir: boolean;
  label: string;
}

export interface FileScopeConfigDto {
  receiveDir: string;
  sharedEntries: HostSharedScopeEntryDto[];
}

export interface SessionHistoryEntryDto {
  id: string;
  peerName: string;
  peerPlatform: string;
  authMethod: string;
  role: SessionRole;
  permissions: SessionPermissions;
  startedAtMs: number;
  endedAtMs: number;
  durationSecs: number;
  outcome: string;
  failureReason?: string | null;
}

export interface HostStatusSnapshot {
  hostBinaryFound: boolean;
  hostBinaryPath: string;
  running: boolean;
  online: boolean;
  inSession: boolean;
  activeClients: number;
  connectedClientNames: string[];
  pid: number | null;
  deviceId: string;
  serverUrl: string;
  statusMessage: string;
  elevatedServiceRunning: boolean;
  disableRemoteMouse: boolean;
  disableRemoteKeyboard: boolean;
  allowMultiClient: boolean;
  maxClients: number;
  requireApproval: boolean;
  multiControllerCollab: boolean;
  resumeWindowSecs?: number;
  inputPaused: boolean;
  pendingRequests: PendingRequestDto[];
  activeSessions: ActiveSessionDto[];
  activeInvites: ActiveInviteDto[];
  trustedDevices: TrustedDeviceDto[];
  fileScope: FileScopeConfigDto;
  recentHistory: SessionHistoryEntryDto[];
  recentLogs: string[];
}

export function isDesktopHostSupported(): boolean {
  return isTauriEnv() && !isAndroidHostEnv();
}

export async function getHostConfig(): Promise<HostUiConfig> {
  return await invoke<HostUiConfig>("get_host_config");
}

export async function saveHostConfig(config: HostUiConfig): Promise<HostUiConfig> {
  return await invoke<HostUiConfig>("save_host_config", { config });
}

export async function getHostStatus(): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("get_host_status");
}

export async function startLocalHost(config: HostUiConfig): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("start_host", { config });
}

export async function stopLocalHost(): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("stop_host");
}

export async function generateHostPassword(): Promise<string> {
  return await invoke<string>("generate_host_password");
}

export async function setHostInputPolicy(
  disableRemoteMouse: boolean,
  disableRemoteKeyboard: boolean,
  allowMultiClient?: boolean,
  maxClients?: number,
  requireApproval?: boolean,
  multiControllerCollab?: boolean,
  resumeWindowSecs?: number
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("set_host_input_policy", {
    disableRemoteMouse,
    disableRemoteKeyboard,
    allowMultiClient,
    maxClients,
    requireApproval,
    multiControllerCollab,
    resumeWindowSecs,
  });
}

export async function approveHostSession(
  sessionId: string,
  role: SessionRole,
  permissions: SessionPermissions,
  trustDevice = false,
  unattendedAllowed = false
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("approve_host_session", {
    sessionId,
    role,
    permissions,
    trustDevice,
    unattendedAllowed,
  });
}

export async function createHostInvite(
  label: string,
  role: SessionRole,
  permissions: SessionPermissions,
  ttlSecs: number,
  singleUse: boolean
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("create_host_invite", {
    label,
    role,
    permissions,
    ttlSecs,
    singleUse,
  });
}

export async function revokeHostInvite(
  inviteId: string
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("revoke_host_invite", {
    inviteId,
  });
}

export async function trustActiveHostSession(
  sessionId: string
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("trust_active_host_session", {
    sessionId,
  });
}

export async function renameTrustedDevice(
  deviceKeyId: string,
  name: string
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("rename_trusted_device", {
    deviceKeyId,
    name,
  });
}

export async function updateTrustedDevicePolicy(
  deviceKeyId: string,
  role: SessionRole,
  permissions: SessionPermissions,
  unattendedAllowed: boolean
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("update_trusted_device_policy", {
    deviceKeyId,
    role,
    permissions,
    unattendedAllowed,
  });
}

export async function removeTrustedDevice(
  deviceKeyId: string
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("remove_trusted_device", {
    deviceKeyId,
  });
}

export async function updateHostFileScope(
  receiveDir: string,
  sharedPaths: string[]
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("update_host_file_scope", {
    receiveDir,
    sharedPaths,
  });
}

export async function clearHostSessionHistory(): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("clear_host_session_history");
}

export async function pickNativeFolder(title?: string): Promise<string | null> {
  return await invoke<string | null>("pick_native_folder", { title });
}

export async function pickNativeFiles(title?: string): Promise<string[]> {
  return await invoke<string[]>("pick_native_files", { title });
}

export async function openLocalFolder(path?: string): Promise<void> {
  await invoke<void>("open_local_folder", { path });
}

export async function rejectHostSession(
  sessionId: string,
  reason?: string
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("reject_host_session", {
    sessionId,
    reason,
  });
}

export async function updateHostSessionPermissions(
  sessionId: string,
  role: SessionRole,
  permissions: SessionPermissions
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("update_host_session_permissions", {
    sessionId,
    role,
    permissions,
  });
}

export async function denyHostControlRequest(
  sessionId: string
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("deny_host_control_request", {
    sessionId,
  });
}

export async function kickHostSession(
  sessionId: string
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("kick_host_session", {
    sessionId,
  });
}

export async function kickAllHostSessions(): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("kick_all_host_sessions");
}

export async function setHostInputPaused(
  paused: boolean
): Promise<HostStatusSnapshot> {
  return await invoke<HostStatusSnapshot>("set_host_input_paused", {
    paused,
  });
}

export async function listenHostStatus(
  handler: (snap: HostStatusSnapshot) => void
): Promise<UnlistenFn> {
  return await listen<HostStatusSnapshot>("host-status-changed", (ev) => {
    handler(ev.payload);
  });
}

export async function listenHostApprovalRequested(
  handler: (pending: PendingRequestDto[]) => void
): Promise<UnlistenFn> {
  return await listen<PendingRequestDto[]>("host-approval-requested", (ev) => {
    handler(ev.payload);
  });
}

export async function listenHostEmergencyStopped(
  handler: () => void
): Promise<UnlistenFn> {
  return await listen("host-emergency-stopped", () => {
    handler();
  });
}

export async function listenHostFocusApproval(
  handler: (sessionId: string) => void
): Promise<UnlistenFn> {
  return await listen<string>("host-focus-approval", (ev) => {
    handler(ev.payload);
  });
}

export async function takePendingDeepLink(): Promise<string | null> {
  if (!isTauriEnv()) return null;
  try {
    return await invoke<string | null>("take_pending_deep_link");
  } catch {
    return null;
  }
}

export async function listenDeepLinkReceived(
  handler: (uri: string) => void
): Promise<UnlistenFn> {
  return await listen<{ uri: string }>("deep-link-received", (ev) => {
    if (ev.payload?.uri) {
      handler(ev.payload.uri);
    }
  });
}
