export const PROTOCOL_VERSION = 1;
export const DC_INPUT_FAST = "input-fast";
export const DC_CONTROL_RELIABLE = "control-reliable";
export const DC_FILE_TRANSFER = "file-transfer";

export type ClientPlatform = "windows" | "macos" | "linux" | "android" | "web";
export type QualityMode = "office_clarity" | "smooth_low_latency";
export type QualityPreset = "ultra" | "hd" | "sd" | "smooth";
export type FpsPreset = 30 | 60 | 90;
export type MouseButton = "left" | "right" | "middle" | "back" | "forward";
export type SessionRole = "controller" | "viewer";

export interface SessionPermissions {
  view: boolean;
  mouse: boolean;
  keyboard: boolean;
  clipboard: boolean;
  audio: boolean;
  admin: boolean;
  fileTransfer?: boolean;
}

export const VIEW_ONLY_PERMISSIONS: SessionPermissions = {
  view: true,
  mouse: false,
  keyboard: false,
  clipboard: false,
  audio: false,
  admin: false,
  fileTransfer: false,
};

/**
 * AUTH-05: Minimal default permissions for a new control session.
 * Clipboard, audio, file transfer, and admin are strictly OFF unless explicitly granted.
 */
export const STANDARD_CONTROL_PERMISSIONS: SessionPermissions = {
  view: true,
  mouse: true,
  keyboard: true,
  clipboard: false,
  audio: false,
  admin: false,
  fileTransfer: false,
};

/**
 * AUTH-05 #3: Upgrading a viewer to controller adds ONLY mouse + keyboard,
 * preserving all existing data/audio/file/admin permissions without silent escalation.
 */
export function upgradePermissionsToController(
  current: SessionPermissions
): SessionPermissions {
  return {
    view: true,
    mouse: true,
    keyboard: true,
    clipboard: Boolean(current.clipboard),
    audio: Boolean(current.audio),
    admin: Boolean(current.admin),
    fileTransfer: Boolean(current.fileTransfer),
  };
}

/**
 * AUTH-05 #4: Natural-language Chinese summary of the exact permissions being granted.
 */
export function summarizePermissionsNatural(
  role: SessionRole,
  perms: SessionPermissions
): string {
  const isViewer = role === "viewer";
  const allowMouse = !isViewer && Boolean(perms.mouse);
  const allowKeyboard = !isViewer && Boolean(perms.keyboard);
  const allowClipboard = Boolean(perms.clipboard);
  const allowAudio = Boolean(perms.audio);
  const allowFile = Boolean(perms.fileTransfer);
  const allowAdmin = !isViewer && Boolean(perms.admin);

  const allowed: string[] = [];
  const denied: string[] = [];

  if (allowMouse && allowKeyboard) {
    allowed.push("操作鼠标键盘");
  } else if (allowMouse) {
    allowed.push("操作鼠标");
    denied.push("操作键盘");
  } else if (allowKeyboard) {
    allowed.push("操作键盘");
    denied.push("操作鼠标");
  } else {
    denied.push("操作鼠标键盘");
  }

  if (allowClipboard) allowed.push("读写剪贴板");
  else denied.push("读取剪贴板");

  if (allowAudio) allowed.push("播放电脑声音");
  else denied.push("播放声音");

  if (allowFile) allowed.push("传输文件");
  else denied.push("传输文件");

  if (allowAdmin) allowed.push("执行管理员/UAC操作");
  else denied.push("管理员操作");

  const allowPart =
    allowed.length > 0
      ? `对方可以查看画面并${allowed.join("、")}`
      : "对方仅可查看画面";
  const denyPart =
    denied.length > 0 ? `，不能${denied.join("、")}` : "";
  return `${allowPart}${denyPart}。`;
}

export function summarizePermissionsCompact(
  role: SessionRole,
  perms: SessionPermissions
): string {
  const tags: string[] = ["画面"];
  if (role === "controller") {
    if (perms.mouse) tags.push("鼠标");
    if (perms.keyboard) tags.push("键盘");
  }
  if (perms.clipboard) tags.push("剪贴板");
  if (perms.audio) tags.push("声音");
  if (perms.fileTransfer) tags.push("文件");
  if (role === "controller" && perms.admin) tags.push("管理员");
  return tags.join(" · ");
}

export type ConflictPolicy = "ask" | "auto_rename" | "overwrite" | "skip";

export interface SharedItemInfo {
  entryId: string;
  name: string;
  isDir: boolean;
  sizeBytes: number;
  modifiedAtMs: number;
  relName?: string;
}

export type FileMessage =
  | { type: "list_request"; entry_id?: string | null }
  | {
      type: "list_response";
      allowed: boolean;
      receive_enabled: boolean;
      receive_label: string;
      scope_summary: string;
      parent_entry_id?: string | null;
      entries: SharedItemInfo[];
    }
  | {
      type: "upload_init";
      transfer_id: string;
      file_name: string;
      total_bytes: number;
      sha256?: string | null;
      conflict_policy: ConflictPolicy;
      resume_offset: number;
    }
  | {
      type: "upload_ready";
      transfer_id: string;
      accept_offset: number;
      saved_name: string;
    }
  | {
      type: "upload_conflict";
      transfer_id: string;
      file_name: string;
      existing_size: number;
      suggested_name: string;
    }
  | {
      type: "upload_ack";
      transfer_id: string;
      received_bytes: number;
    }
  | {
      type: "upload_complete";
      transfer_id: string;
      sha256?: string | null;
    }
  | {
      type: "download_init";
      transfer_id: string;
      entry_id: string;
      rel_name?: string | null;
      resume_offset: number;
    }
  | {
      type: "download_meta";
      transfer_id: string;
      file_name: string;
      total_bytes: number;
      start_offset: number;
      sha256: string;
    }
  | {
      type: "download_ack";
      transfer_id: string;
      received_bytes: number;
    }
  | { type: "transfer_pause"; transfer_id: string }
  | { type: "transfer_resume"; transfer_id: string; offset: number }
  | { type: "transfer_cancel"; transfer_id: string; reason: string }
  | {
      type: "transfer_done";
      transfer_id: string;
      saved_name: string;
      total_bytes: number;
      sha256: string;
    }
  | {
      type: "transfer_error";
      transfer_id?: string | null;
      code: string;
      message: string;
    };

export interface StreamSettings {
  qualityPreset: QualityPreset;
  targetFps: FpsPreset;
  autoAdapt: boolean;
}

export type SpecialCombo =
  | "ctrl_alt_del"
  | "task_manager"
  | "lock_screen"
  | "show_desktop";

export type AndroidNavAction =
  | "back"
  | "home"
  | "recents"
  | "notifications"
  | "quick_settings"
  | "lock_screen"
  | "volume_up"
  | "volume_down";

export const XINPUT_BUTTONS = {
  DPAD_UP: 0x0001,
  DPAD_DOWN: 0x0002,
  DPAD_LEFT: 0x0004,
  DPAD_RIGHT: 0x0008,
  START: 0x0010,
  BACK: 0x0020,
  LEFT_THUMB: 0x0040,
  RIGHT_THUMB: 0x0080,
  LB: 0x0100,
  RB: 0x0200,
  GUIDE: 0x0400,
  A: 0x1000,
  B: 0x2000,
  X: 0x4000,
  Y: 0x8000,
} as const;

export interface GamepadStatePayload {
  padIndex: number;
  buttons: number;
  lt: number;
  rt: number;
  lx: number;
  ly: number;
  rx: number;
  ry: number;
}

export interface HostCapabilities {
  os: string;
  encoders: string[];
  has_audio: boolean;
  uac_supported: boolean;
  width: number;
  height: number;
}

export interface IceServerConfig {
  urls: string[];
  username?: string;
  credential?: string;
}

export type SignalMessage =
  | {
      type: "client_connect";
      protocol_version: number;
      device_id: string;
      password: string;
      client_name: string;
      client_platform: ClientPlatform;
      server_token?: string;
      invite_token?: string;
      trust_token?: string;
      resume_token?: string;
      client_device_id?: string;
    }
  | {
      type: "session_approved";
      session_id: string;
      host_name: string;
      host_capabilities: HostCapabilities;
      ice_servers: IceServerConfig[];
    }
  | {
      type: "sdp_offer";
      session_id: string;
      sdp: string;
    }
  | {
      type: "sdp_answer";
      session_id: string;
      sdp: string;
    }
  | {
      type: "ice_candidate";
      session_id: string;
      candidate: string;
      sdp_mid?: string | null;
      sdp_mline_index?: number | null;
    }
  | {
      type: "session_end";
      session_id: string;
      reason: string;
    }
  | {
      type: "ping";
      ts_ms: number;
    }
  | {
      type: "pong";
      ts_ms: number;
    }
  | {
      type: "error";
      code: string;
      message: string;
    };

export type ControlMessage =
  | {
      type: "mouse_button";
      button: MouseButton;
      pressed: boolean;
      x_norm?: number;
      y_norm?: number;
    }
  | {
      type: "key_event";
      code: string;
      pressed: boolean;
    }
  | {
      type: "release_all_keys";
    }
  | {
      type: "text_input";
      text: string;
    }
  | {
      type: "clipboard_sync";
      text: string;
    }
  | {
      type: "clipboard_once";
      text: string;
    }
  | {
      type: "request_clipboard_read";
    }
  | {
      type: "set_clipboard_auto_sync";
      enabled: boolean;
    }
  | {
      type: "request_control";
    }
  | {
      type: "session_permissions_sync";
      role: SessionRole;
      permissions: SessionPermissions;
      controller_name?: string | null;
      input_paused?: boolean;
    }
  | {
      type: "trust_grant";
      device_key_id: string;
      trust_token: string;
      host_device_id: string;
      host_name: string;
    }
  | {
      type: "session_resume_grant";
      resume_token: string;
      expires_at_ms: number;
      window_secs: number;
    }
  | {
      type: "set_quality_mode";
      mode: QualityMode;
      max_bitrate_kbps?: number;
      max_fps?: number;
      scale?: number;
      auto_adapt?: boolean;
    }
  | {
      type: "set_audio_enabled";
      enabled: boolean;
    }
  | {
      type: "request_keyframe";
    }
  | {
      type: "trigger_special_combo";
      combo: SpecialCombo;
    }
  | {
      type: "android_action";
      action: AndroidNavAction;
    }
  | ({
      type: "gamepad_state";
    } & GamepadStatePayload)
  | {
      type: "gamepad_rumble";
      pad_index?: number;
      large_motor: number;
      small_motor: number;
    }
  | {
      type: "cursor_state";
      visible: boolean;
    }
  | {
      type: "stats_ping";
      seq: number;
      client_ts_ms: number;
    }
  | {
      type: "stats_pong";
      seq: number;
      client_ts_ms: number;
      encode_ms: number;
      fps: number;
      bitrate_kbps: number;
      encoder_name: string;
      width: number;
      height: number;
      is_secure_desktop: boolean;
      remote_mouse_disabled?: boolean;
      remote_keyboard_disabled?: boolean;
      active_clients?: number;
      role?: SessionRole;
      permissions?: SessionPermissions;
      controller_name?: string | null;
      input_paused?: boolean;
      gamepad_vigem_available?: boolean;
      cursor_visible?: boolean;
    };

export interface HudStats {
  rttMs: number;
  encodeMs: number;
  fps: number;
  bitrateKbps: number;
  encoderName: string;
  width: number;
  height: number;
  connectionType: "P2P直连" | "服务器中继" | "探测中";
  remoteCursorVisible?: boolean | null;
  isSecureDesktop: boolean;
  packetLossPct: number;
  jitterMs: number;
  autoAdapted: boolean;
  effectiveQualityLabel: string;
  remoteMouseDisabled: boolean;
  remoteKeyboardDisabled: boolean;
  activeClients: number;
  role: SessionRole;
  permissions: SessionPermissions;
  controllerName: string;
  inputPaused: boolean;
  qualityTier?: "measuring" | "good" | "fair" | "poor";
  hostOs?: string;
  gamepadVigemAvailable?: boolean;
}

export interface ConnectionProfile {
  serverUrl: string;
  serverToken: string;
  certFingerprint: string;
  insecureTls: boolean;
  updateBaseUrl?: string;
  deviceId: string;
  password: string;
  clientName: string;
  defaultMode: QualityMode;
  qualityPreset?: QualityPreset;
  targetFps?: FpsPreset;
  autoAdapt?: boolean;
  rememberPassword: boolean;
  presetName?: string;
  autoConnect?: boolean;
  inviteToken?: string;
  trustToken?: string;
  /** RL-04: Memory-only short-lived session recovery credential. NEVER persisted to disk. */
  resumeToken?: string;
  clientDeviceId?: string;
}

// 5-byte compact binary encoders for the unordered `input-fast` DataChannel.
export function encodeMouseMoveAbs(xNorm: number, yNorm: number): ArrayBuffer {
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x01);
  view.setUint16(1, Math.max(0, Math.min(65535, Math.round(xNorm))), true);
  view.setUint16(3, Math.max(0, Math.min(65535, Math.round(yNorm))), true);
  return buf;
}

export function encodeMouseMoveRel(dx: number, dy: number): ArrayBuffer {
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x02);
  view.setInt16(1, Math.max(-32768, Math.min(32767, Math.round(dx))), true);
  view.setInt16(3, Math.max(-32768, Math.min(32767, Math.round(dy))), true);
  return buf;
}

export function encodeMouseWheel(dx: number, dy: number): ArrayBuffer {
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x03);
  view.setInt16(1, Math.max(-32768, Math.min(32767, Math.round(dx))), true);
  view.setInt16(3, Math.max(-32768, Math.min(32767, Math.round(dy))), true);
  return buf;
}

// 16-byte compact binary encoder for virtual Xbox 360 gamepad snapshots (`opcode = 0x04`).
export function encodeGamepadState(gp: GamepadStatePayload): ArrayBuffer {
  const buf = new ArrayBuffer(16);
  const view = new DataView(buf);
  view.setUint8(0, 0x04);
  view.setUint16(1, gp.buttons & 0xffff, true);
  view.setUint8(3, Math.max(0, Math.min(255, Math.round(gp.lt))));
  view.setUint8(4, Math.max(0, Math.min(255, Math.round(gp.rt))));
  view.setInt16(5, Math.max(-32768, Math.min(32767, Math.round(gp.lx))), true);
  view.setInt16(7, Math.max(-32768, Math.min(32767, Math.round(gp.ly))), true);
  view.setInt16(9, Math.max(-32768, Math.min(32767, Math.round(gp.rx))), true);
  view.setInt16(11, Math.max(-32768, Math.min(32767, Math.round(gp.ry))), true);
  view.setUint8(13, Math.max(0, Math.min(3, Math.round(gp.padIndex || 0))));
  view.setUint8(14, 0);
  view.setUint8(15, 0);
  return buf;
}
