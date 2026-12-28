import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface NativeSystemKeyEvent {
  code: string;
  pressed: boolean;
}

export interface NativeCaptureReleasedEvent {
  reason: string;
}

function isTauriDesktop(): boolean {
  return (
    typeof window !== "undefined" &&
    "__TAURI_INTERNALS__" in window &&
    !("AndroidLiteDesk" in window)
  );
}

/**
 * Configures native Windows PC input capture:
 * - `captureSystemKeys`: intercepts Win (LWIN/RWIN) via WH_KEYBOARD_LL while LiteDesk is focused
 *   so ONLY the remote PC opens its Start Menu / executes Win shortcuts (never both PCs!).
 * - `lockCursor`: confines the local mouse cursor inside the LiteDesk client rect via Win32 ClipCursor
 *   so the cursor never escapes the screen during gaming (automatically released on Ctrl+Alt, Alt+Tab, or blur).
 */
export async function setPcInputCapture(
  captureSystemKeys: boolean,
  lockCursor: boolean
): Promise<boolean> {
  if (!isTauriDesktop()) return false;
  try {
    await invoke("set_pc_input_capture", {
      captureSystemKeys,
      lockCursor,
    });
    return true;
  } catch {
    return false;
  }
}

export async function listenNativeSystemKey(
  onKey: (ev: NativeSystemKeyEvent) => void
): Promise<() => void> {
  if (!isTauriDesktop()) return () => {};
  try {
    return await listen<NativeSystemKeyEvent>("native-system-key", (event) => {
      if (event.payload) onKey(event.payload);
    });
  } catch {
    return () => {};
  }
}

export async function listenNativeCaptureReleased(
  onReleased: (ev: NativeCaptureReleasedEvent) => void
): Promise<() => void> {
  if (!isTauriDesktop()) return () => {};
  try {
    return await listen<NativeCaptureReleasedEvent>(
      "native-capture-released",
      (event) => {
        if (event.payload) onReleased(event.payload);
      }
    );
  } catch {
    return () => {};
  }
}
