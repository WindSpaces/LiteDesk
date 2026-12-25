import { invoke } from "@tauri-apps/api/core";
import { isAndroidHostEnv, isTauriEnv } from "./signaling";

export interface StorageSecurityInfo {
  backend: string;
  label: string;
  isOsSecure: boolean;
}

export interface ClientTrustedHostMeta {
  hostDeviceId: string;
  hostName: string;
  deviceKeyId: string;
  savedAtMs: number;
  storageLabel: string;
}

const CLIENT_DEVICE_ID_KEY = "litedesk_client_device_id_v1";
const TRUSTED_META_KEY = "litedesk_trusted_hosts_meta_v1";
const FALLBACK_TOKEN_PREFIX = "litedesk_trust_tok_v1:";

export function getOrCreateClientDeviceId(): string {
  try {
    const existing = localStorage.getItem(CLIENT_DEVICE_ID_KEY);
    if (existing && existing.length >= 8) {
      return existing;
    }
    const created =
      typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
        ? `cli-${crypto.randomUUID().replace(/-/g, "").slice(0, 16)}`
        : `cli-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
    localStorage.setItem(CLIENT_DEVICE_ID_KEY, created);
    return created;
  } catch {
    return `cli-${Date.now().toString(36)}`;
  }
}

export async function getStorageSecurityInfo(): Promise<StorageSecurityInfo> {
  if (isTauriEnv() && !isAndroidHostEnv()) {
    try {
      return await invoke<StorageSecurityInfo>("get_storage_security_info");
    } catch {
      // Fallback below
    }
  }
  return {
    backend: "app_local_storage",
    label: "仅本机应用存储（非系统凭据库）",
    isOsSecure: false,
  };
}

export function listClientTrustedHosts(): ClientTrustedHostMeta[] {
  try {
    const raw = localStorage.getItem(TRUSTED_META_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function saveMetaList(list: ClientTrustedHostMeta[]): void {
  try {
    localStorage.setItem(TRUSTED_META_KEY, JSON.stringify(list));
  } catch {
    // Ignore
  }
}

export async function saveTrustedHostCredential(
  hostDeviceId: string,
  deviceKeyId: string,
  trustToken: string,
  hostName: string
): Promise<StorageSecurityInfo> {
  const sec = await getStorageSecurityInfo();
  const cleanId = hostDeviceId.trim();
  const key = `trust:${cleanId}`;

  if (sec.isOsSecure && isTauriEnv() && !isAndroidHostEnv()) {
    await invoke("save_secure_secret", { key, value: trustToken });
  } else {
    try {
      localStorage.setItem(`${FALLBACK_TOKEN_PREFIX}${cleanId}`, trustToken);
    } catch {
      // Ignore
    }
  }

  const next: ClientTrustedHostMeta = {
    hostDeviceId: cleanId,
    hostName: hostName.trim() || cleanId,
    deviceKeyId,
    savedAtMs: Date.now(),
    storageLabel: sec.label,
  };
  const existing = listClientTrustedHosts().filter(
    (item) => item.hostDeviceId !== cleanId
  );
  saveMetaList([next, ...existing]);
  return sec;
}

export async function loadTrustedHostToken(
  hostDeviceId: string
): Promise<string | null> {
  const cleanId = hostDeviceId.trim();
  if (!cleanId) return null;

  if (isTauriEnv() && !isAndroidHostEnv()) {
    try {
      const fromOs = await invoke<string | null>("load_secure_secret", {
        key: `trust:${cleanId}`,
      });
      if (fromOs) return fromOs;
    } catch {
      // Fall through
    }
  }

  try {
    return localStorage.getItem(`${FALLBACK_TOKEN_PREFIX}${cleanId}`);
  } catch {
    return null;
  }
}

export async function deleteTrustedHostCredential(
  hostDeviceId: string
): Promise<void> {
  const cleanId = hostDeviceId.trim();
  if (!cleanId) return;

  if (isTauriEnv() && !isAndroidHostEnv()) {
    await invoke("delete_secure_secret", { key: `trust:${cleanId}` }).catch(
      () => {}
    );
  }
  try {
    localStorage.removeItem(`${FALLBACK_TOKEN_PREFIX}${cleanId}`);
  } catch {
    // Ignore
  }
  const remaining = listClientTrustedHosts().filter(
    (item) => item.hostDeviceId !== cleanId
  );
  saveMetaList(remaining);
}
