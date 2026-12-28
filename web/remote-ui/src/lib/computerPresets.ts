import type {
  ConnectionProfile,
  FpsPreset,
  QualityMode,
  QualityPreset,
} from "../types/protocol";
import {
  normalizeFpsPreset,
  normalizeQualityPreset,
} from "./streamQuality";

export interface ComputerPreset {
  id: string;
  name: string;
  serverUrl: string;
  deviceId: string;
  password: string;
  serverToken: string;
  certFingerprint: string;
  insecureTls: boolean;
  updateBaseUrl?: string;
  defaultMode: QualityMode;
  qualityPreset: QualityPreset;
  targetFps: FpsPreset;
  autoAdapt: boolean;
  rememberPassword: boolean;
  updatedAt: number;
  lastConnectedAt?: number;
}

export interface ParsedHostShareInfo {
  deviceId?: string;
  password?: string;
  serverUrl?: string;
  serverToken?: string;
  certFingerprint?: string;
}

const PRESETS_STORAGE_KEY = "litedesk_computer_presets_v1";
const ACTIVE_PRESET_KEY = "litedesk_active_preset_id_v1";

export function createPresetId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `pc-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

export function extractServerHostLabel(serverUrl: string): string {
  const raw = (serverUrl || "").trim();
  if (!raw) return "默认信令";
  try {
    const parsed = new URL(raw);
    return parsed.host || raw;
  } catch {
    return raw.replace(/^wss?:\/\//i, "").replace(/\/.*$/, "") || raw;
  }
}

/**
 * Parse connection info copied from LiteDesk's "允许控制本机 -> 复制连接信息"
 * or simple key:value lines (设备 ID / 访问密码 / 信令服务器 / Token / 指纹).
 */
export function parseHostShareText(raw: string): ParsedHostShareInfo {
  const text = (raw || "").trim();
  if (!text) return {};
  const result: ParsedHostShareInfo = {};

  const lines = text.split(/\r?\n/);
  for (const line of lines) {
    const clean = line.trim();
    if (!clean) continue;

    const devMatch = clean.match(/^(?:设备\s*ID|device[_\s-]*id)\s*[:：=]\s*(\S+)/i);
    if (devMatch) {
      result.deviceId = devMatch[1].trim();
      continue;
    }

    const pwdMatch = clean.match(/^(?:访问密码|连接密码|密码|password)\s*[:：=]\s*(.+)$/i);
    if (pwdMatch) {
      result.password = pwdMatch[1].trim();
      continue;
    }

    const srvMatch = clean.match(/^(?:信令服务器|服务器地址|服务器|server[_\s-]*url)\s*[:：=]\s*(\S+)/i);
    if (srvMatch) {
      result.serverUrl = srvMatch[1].trim();
      continue;
    }

    const tokMatch = clean.match(/^(?:服务器\s*Token|server[_\s-]*token|token)\s*[:：=]\s*(\S+)/i);
    if (tokMatch) {
      result.serverToken = tokMatch[1].trim();
      continue;
    }

    const fpMatch = clean.match(/^(?:证书指纹|指纹|cert[_\s-]*fingerprint|fingerprint)\s*[:：=]\s*(\S+)/i);
    if (fpMatch) {
      result.certFingerprint = fpMatch[1].trim();
      continue;
    }
  }

  return result;
}

export function profileFromPreset(
  preset: ComputerPreset,
  fallbackBase: ConnectionProfile,
  cloudPreset?: Partial<ConnectionProfile> | null
): ConnectionProfile {
  return {
    serverUrl:
      preset.serverUrl.trim() ||
      cloudPreset?.serverUrl ||
      fallbackBase.serverUrl,
    serverToken:
      preset.serverToken.trim() ||
      cloudPreset?.serverToken ||
      fallbackBase.serverToken ||
      "",
    certFingerprint:
      preset.certFingerprint.trim() ||
      cloudPreset?.certFingerprint ||
      fallbackBase.certFingerprint ||
      "",
    updateBaseUrl:
      preset.updateBaseUrl?.trim() ||
      cloudPreset?.updateBaseUrl ||
      fallbackBase.updateBaseUrl ||
      "",
    insecureTls: preset.serverUrl.trim()
      ? Boolean(preset.insecureTls)
      : cloudPreset
        ? Boolean(cloudPreset.insecureTls)
        : fallbackBase.insecureTls,
    deviceId: preset.deviceId.trim(),
    password: preset.password,
    clientName: fallbackBase.clientName || "LiteDesk PC",
    defaultMode: preset.targetFps >= 60 ? "smooth_low_latency" : "office_clarity",
    qualityPreset: preset.qualityPreset,
    targetFps: preset.targetFps,
    autoAdapt: preset.autoAdapt,
    rememberPassword: preset.rememberPassword ?? true,
  };
}

export function presetFromProfile(
  name: string,
  profile: ConnectionProfile,
  existingId?: string
): ComputerPreset {
  const qualityPreset = normalizeQualityPreset(
    profile.qualityPreset,
    profile.defaultMode
  );
  const targetFps = normalizeFpsPreset(profile.targetFps, profile.defaultMode);
  return {
    id: existingId || createPresetId(),
    name: name.trim() || profile.deviceId.trim() || "未命名电脑",
    serverUrl: profile.serverUrl.trim(),
    deviceId: profile.deviceId.trim(),
    password: profile.rememberPassword ? profile.password : "",
    serverToken: profile.serverToken.trim(),
    certFingerprint: profile.certFingerprint.trim(),
    insecureTls: Boolean(profile.insecureTls),
    updateBaseUrl: profile.updateBaseUrl?.trim() || "",
    defaultMode: targetFps >= 60 ? "smooth_low_latency" : "office_clarity",
    qualityPreset,
    targetFps,
    autoAdapt: profile.autoAdapt ?? true,
    rememberPassword: profile.rememberPassword,
    updatedAt: Date.now(),
  };
}

export function loadComputerPresets(
  seedProfile: ConnectionProfile,
  cloudPreset?: Partial<ConnectionProfile> | null
): { presets: ComputerPreset[]; activeId: string | null } {
  let presets: ComputerPreset[] = [];
  let activeId: string | null = null;

  try {
    const raw = localStorage.getItem(PRESETS_STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed)) {
        presets = parsed
          .filter(
            (item): item is ComputerPreset =>
              item &&
              typeof item === "object" &&
              typeof item.id === "string" &&
              typeof item.deviceId === "string"
          )
          .map((item) => ({
            ...item,
            name: (item.name || item.deviceId || "未命名电脑").trim(),
            serverUrl: (item.serverUrl || cloudPreset?.serverUrl || "").trim(),
            serverToken: item.serverToken ?? cloudPreset?.serverToken ?? "",
            certFingerprint:
              item.certFingerprint ?? cloudPreset?.certFingerprint ?? "",
            insecureTls: Boolean(item.insecureTls),
            defaultMode:
              item.defaultMode === "smooth_low_latency"
                ? "smooth_low_latency"
                : "office_clarity",
            qualityPreset: normalizeQualityPreset(
              item.qualityPreset,
              item.defaultMode
            ),
            targetFps: normalizeFpsPreset(item.targetFps, item.defaultMode),
            autoAdapt: item.autoAdapt ?? true,
            rememberPassword: item.rememberPassword ?? true,
            updatedAt: typeof item.updatedAt === "number" ? item.updatedAt : Date.now(),
          }));
      }
    }
    activeId = localStorage.getItem(ACTIVE_PRESET_KEY);
  } catch {
    // Ignore storage read errors
  }

  // First-run migration: seed one default computer preset from the current profile or cloud preset
  if (presets.length === 0) {
    const seedDeviceId = (seedProfile.deviceId || cloudPreset?.deviceId || "").trim();
    const seedServer = (seedProfile.serverUrl || cloudPreset?.serverUrl || "").trim();
    if (seedDeviceId && seedServer) {
      const seeded: ComputerPreset = {
        id: createPresetId(),
        name: `默认电脑 (${seedDeviceId})`,
        serverUrl: seedServer,
        deviceId: seedDeviceId,
        password: seedProfile.rememberPassword ? seedProfile.password : "",
        serverToken: seedProfile.serverToken || cloudPreset?.serverToken || "",
        certFingerprint:
          seedProfile.certFingerprint || cloudPreset?.certFingerprint || "",
        insecureTls: Boolean(seedProfile.insecureTls),
        updateBaseUrl:
          seedProfile.updateBaseUrl || cloudPreset?.updateBaseUrl || "",
        defaultMode: seedProfile.defaultMode || "office_clarity",
        qualityPreset: normalizeQualityPreset(
          seedProfile.qualityPreset,
          seedProfile.defaultMode
        ),
        targetFps: normalizeFpsPreset(
          seedProfile.targetFps,
          seedProfile.defaultMode
        ),
        autoAdapt: seedProfile.autoAdapt ?? true,
        rememberPassword: seedProfile.rememberPassword ?? true,
        updatedAt: Date.now(),
      };
      presets = [seeded];
      activeId = seeded.id;
      saveComputerPresets(presets, activeId);
    }
  }

  if (activeId && !presets.some((p) => p.id === activeId)) {
    activeId = presets[0]?.id ?? null;
  } else if (!activeId && presets.length > 0) {
    activeId = presets[0].id;
  }

  return { presets, activeId };
}

export function saveComputerPresets(
  presets: ComputerPreset[],
  activeId: string | null
): void {
  try {
    localStorage.setItem(PRESETS_STORAGE_KEY, JSON.stringify(presets));
    if (activeId) {
      localStorage.setItem(ACTIVE_PRESET_KEY, activeId);
    } else {
      localStorage.removeItem(ACTIVE_PRESET_KEY);
    }
  } catch {
    // Ignore storage write errors
  }
}
