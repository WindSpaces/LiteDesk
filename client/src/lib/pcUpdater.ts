import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ConnectionProfile } from "../types/protocol";
import { isAndroidHostEnv, isTauriEnv } from "./signaling";

export interface PcUpdateCheckResult {
  currentVersion: string;
  available: boolean;
  hasUpdate: boolean;
  versionCode: number;
  versionName: string;
  fileName: string;
  sizeBytes: number;
  sha256: string;
  changelog: string;
  publishedAt: number;
  downloadPath: string;
}

export interface PcUpdateProgress {
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
}

export type PcUpdatePhase =
  | "idle"
  | "checking"
  | "up_to_date"
  | "available"
  | "downloading"
  | "ready"
  | "installing"
  | "error";

export interface PcUpdateState {
  supported: boolean;
  currentVersion: string;
  phase: PcUpdatePhase;
  updateSourceUrl: string;
  info: PcUpdateCheckResult | null;
  progress: PcUpdateProgress;
  downloadedPath: string;
  message: string;
}

export function isDesktopUpdaterSupported(): boolean {
  return isTauriEnv() && !isAndroidHostEnv();
}

export function resolveUpdateBaseUrl(
  profile: Partial<ConnectionProfile>,
  presetUpdateUrl?: string
): string {
  const explicit = (profile.updateBaseUrl || "").trim().replace(/\/+$/, "");
  if (explicit) return explicit;

  const preset = (presetUpdateUrl || "").trim().replace(/\/+$/, "");
  if (preset) return preset;

  const serverUrl = (profile.serverUrl || "").trim();
  if (serverUrl) {
    try {
      const normalized = serverUrl
        .replace(/^wss:\/\//i, "https://")
        .replace(/^ws:\/\//i, "http://");
      const parsed = new URL(normalized);
      if (parsed.hostname) {
        return `http://${parsed.hostname}:8765`;
      }
    } catch {
      // Ignore invalid URL
    }
  }
  return "";
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }
  if (bytes >= 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  return `${bytes} B`;
}

export async function getDesktopAppVersion(): Promise<string> {
  if (!isDesktopUpdaterSupported()) return "";
  try {
    return await invoke<string>("get_app_version");
  } catch {
    return "";
  }
}

export async function checkDesktopUpdate(
  updateBaseUrl: string,
  serverToken?: string
): Promise<PcUpdateCheckResult> {
  return await invoke<PcUpdateCheckResult>("check_pc_update", {
    updateBaseUrl: updateBaseUrl.trim(),
    serverToken: serverToken?.trim() || null,
  });
}

export async function downloadDesktopUpdate(
  params: {
    updateBaseUrl: string;
    serverToken?: string;
    downloadPath?: string;
    expectedSha256?: string;
    fileName?: string;
  },
  onProgress: (ev: PcUpdateProgress) => void
): Promise<string> {
  let unlisten: UnlistenFn | null = null;
  try {
    unlisten = await listen<PcUpdateProgress>("pc-update-progress", (ev) => {
      onProgress(ev.payload);
    });
    return await invoke<string>("download_pc_update", {
      updateBaseUrl: params.updateBaseUrl.trim(),
      serverToken: params.serverToken?.trim() || null,
      downloadPath: params.downloadPath?.trim() || null,
      expectedSha256: params.expectedSha256?.trim() || null,
      fileName: params.fileName?.trim() || null,
    });
  } finally {
    if (unlisten) {
      unlisten();
    }
  }
}

export async function installDesktopUpdate(installerPath: string): Promise<void> {
  await invoke("install_pc_update", { installerPath });
}
