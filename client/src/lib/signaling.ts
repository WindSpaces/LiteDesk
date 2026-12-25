import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  PROTOCOL_VERSION,
  type ClientPlatform,
  type ConnectionProfile,
  type SignalMessage,
} from "../types/protocol";

export interface AndroidLiteDeskBridge {
  connectSignaling(paramsJson: string): void;
  sendSignal(msgJson: string): void;
  disconnectSignaling(): void;
  setFullscreen(fullscreen: boolean): void;
  toggleOrientation(): void;
  exitRemote(): void;
  getInitialProfileJson(): string;
  requestAutoFill(): void;
}

declare global {
  interface Window {
    AndroidLiteDesk?: AndroidLiteDeskBridge;
    __onLiteDeskSignal?: (msgJson: string) => void;
    __onLiteDeskClosed?: (reason: string) => void;
    __onLiteDeskConnectResult?: (ok: boolean, errMsg: string) => void;
    __onLiteDeskProfilePush?: (profileJson: string) => void;
  }
}

export function isTauriEnv(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function isAndroidHostEnv(): boolean {
  return typeof window !== "undefined" && typeof window.AndroidLiteDesk !== "undefined";
}

export function toggleAndroidOrientation(): void {
  window.AndroidLiteDesk?.toggleOrientation();
}

export function exitAndroidRemote(): void {
  window.AndroidLiteDesk?.exitRemote();
}

export function requestAndroidAutoFill(): void {
  window.AndroidLiteDesk?.requestAutoFill();
}

export function getAndroidInitialProfile(): Partial<ConnectionProfile> | null {
  try {
    const raw = window.AndroidLiteDesk?.getInitialProfileJson();
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<ConnectionProfile>;
    return parsed && typeof parsed === "object" ? parsed : null;
  } catch {
    return null;
  }
}

export async function detectPlatform(): Promise<ClientPlatform> {
  if (isAndroidHostEnv()) {
    return "android";
  }
  if (isTauriEnv()) {
    try {
      return await invoke<ClientPlatform>("get_platform");
    } catch {
      // Fallback below
    }
  }
  const ua = navigator.userAgent.toLowerCase();
  if (ua.includes("android")) return "android";
  if (ua.includes("win")) return "windows";
  if (ua.includes("mac")) return "macos";
  if (ua.includes("linux")) return "linux";
  return "web";
}

export async function setNativeFullscreen(fullscreen: boolean): Promise<void> {
  if (isAndroidHostEnv()) {
    window.AndroidLiteDesk?.setFullscreen(fullscreen);
    return;
  }
  if (isTauriEnv()) {
    try {
      await invoke("set_fullscreen", { fullscreen });
      return;
    } catch {
      // Fallback to DOM fullscreen
    }
  }
  if (fullscreen && !document.fullscreenElement) {
    await document.documentElement.requestFullscreen?.().catch(() => {});
  } else if (!fullscreen && document.fullscreenElement) {
    await document.exitFullscreen?.().catch(() => {});
  }
}

export interface SignalingBridge {
  connect(profile: ConnectionProfile): Promise<void>;
  send(msg: SignalMessage): Promise<void>;
  disconnect(): Promise<void>;
  onMessage(handler: (msg: SignalMessage) => void): void;
  onClosed(handler: (reason: string) => void): void;
}

/**
 * Signaling client supporting:
 * 1. Android Antigravity Host (OkHttp WebSocket with SHA-256 TLS cert pinning & insecureTls).
 * 2. Tauri Rust TLS socket (PC/Android Tauri builds).
 * 3. Plain browser WebSocket fallback (Vite dev preview).
 */
export function createSignalingBridge(): SignalingBridge {
  let msgHandler: ((msg: SignalMessage) => void) | null = null;
  let closeHandler: ((reason: string) => void) | null = null;
  let unlistenMsg: UnlistenFn | null = null;
  let unlistenClose: UnlistenFn | null = null;
  let browserWs: WebSocket | null = null;

  return {
    onMessage(handler) {
      msgHandler = handler;
    },
    onClosed(handler) {
      closeHandler = handler;
    },

    async connect(profile) {
      await this.disconnect();

      if (isAndroidHostEnv()) {
        await new Promise<void>((resolve, reject) => {
          let settled = false;
          window.__onLiteDeskSignal = (msgJson: string) => {
            try {
              const parsed = JSON.parse(msgJson) as SignalMessage;
              msgHandler?.(parsed);
            } catch {
              // Ignore malformed JSON
            }
          };
          window.__onLiteDeskClosed = (reason: string) => {
            closeHandler?.(reason || "closed");
          };
          window.__onLiteDeskConnectResult = (ok: boolean, errMsg: string) => {
            if (settled) return;
            settled = true;
            if (ok) {
              resolve();
            } else {
              reject(new Error(errMsg || "信令服务器连接失败"));
            }
          };

          window.AndroidLiteDesk!.connectSignaling(
            JSON.stringify({
              serverUrl: profile.serverUrl.trim(),
              deviceId: profile.deviceId.trim(),
              password: profile.password || "",
              clientName: profile.clientName.trim() || "Antigravity Android",
              serverToken: profile.serverToken.trim() || null,
              certFingerprint: profile.certFingerprint.trim() || null,
              insecureTls: profile.insecureTls,
              inviteToken: profile.inviteToken?.trim() || null,
              trustToken: profile.trustToken?.trim() || null,
              resumeToken: profile.resumeToken?.trim() || null,
              clientDeviceId: profile.clientDeviceId?.trim() || null,
            })
          );
        });
        return;
      }

      if (isTauriEnv()) {
        unlistenMsg = await listen<SignalMessage>("signal-message", (ev) => {
          msgHandler?.(ev.payload);
        });
        unlistenClose = await listen<{ reason: string }>(
          "signal-closed",
          (ev) => {
            closeHandler?.(ev.payload.reason);
          }
        );

        await invoke("connect_signaling", {
          params: {
            serverUrl: profile.serverUrl.trim(),
            deviceId: profile.deviceId.trim(),
            password: profile.password || "",
            clientName: profile.clientName.trim() || "LiteDesk Client",
            serverToken: profile.serverToken.trim() || null,
            certFingerprint: profile.certFingerprint.trim() || null,
            insecureTls: profile.insecureTls,
            inviteToken: profile.inviteToken?.trim() || null,
            trustToken: profile.trustToken?.trim() || null,
            resumeToken: profile.resumeToken?.trim() || null,
            clientDeviceId: profile.clientDeviceId?.trim() || null,
          },
        });
        return;
      }

      // Browser fallback (e.g. `npm run dev` outside Tauri).
      const platform = await detectPlatform();
      await new Promise<void>((resolve, reject) => {
        const ws = new WebSocket(profile.serverUrl.trim());
        browserWs = ws;
        let settled = false;

        ws.onopen = () => {
          settled = true;
          const req: SignalMessage = {
            type: "client_connect",
            protocol_version: PROTOCOL_VERSION,
            device_id: profile.deviceId.trim(),
            password: profile.password || "",
            client_name: profile.clientName.trim() || "LiteDesk Web",
            client_platform: platform,
            server_token: profile.serverToken.trim() || undefined,
            invite_token: profile.inviteToken?.trim() || undefined,
            trust_token: profile.trustToken?.trim() || undefined,
            resume_token: profile.resumeToken?.trim() || undefined,
            client_device_id: profile.clientDeviceId?.trim() || undefined,
          };
          ws.send(JSON.stringify(req));
          resolve();
        };
        ws.onmessage = (ev) => {
          try {
            const parsed = JSON.parse(String(ev.data)) as SignalMessage;
            msgHandler?.(parsed);
          } catch {
            // Ignore malformed
          }
        };
        ws.onerror = () => {
          if (!settled) {
            settled = true;
            reject(new Error("WebSocket 连接失败（若使用自签 WSS 请通过 Tauri/Android 客户端运行）"));
          }
        };
        ws.onclose = (ev) => {
          browserWs = null;
          closeHandler?.(ev.reason || "closed");
        };
      });
    },

    async send(msg) {
      if (isAndroidHostEnv()) {
        window.AndroidLiteDesk?.sendSignal(JSON.stringify(msg));
      } else if (isTauriEnv()) {
        await invoke("send_signal", { msg });
      } else if (browserWs && browserWs.readyState === WebSocket.OPEN) {
        browserWs.send(JSON.stringify(msg));
      }
    },

    async disconnect() {
      if (isAndroidHostEnv()) {
        window.__onLiteDeskSignal = undefined;
        window.__onLiteDeskClosed = undefined;
        window.__onLiteDeskConnectResult = undefined;
        window.AndroidLiteDesk?.disconnectSignaling();
      }
      if (unlistenMsg) {
        unlistenMsg();
        unlistenMsg = null;
      }
      if (unlistenClose) {
        unlistenClose();
        unlistenClose = null;
      }
      if (isTauriEnv()) {
        await invoke("disconnect_signaling").catch(() => {});
      }
      if (browserWs) {
        browserWs.close();
        browserWs = null;
      }
    },
  };
}
