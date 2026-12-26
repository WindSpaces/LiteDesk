import {
  XINPUT_BUTTONS,
  type GamepadStatePayload,
  type MouseButton,
} from "../types/protocol";
import { computeWasdKeysFromStick, type GamepadOutputMode } from "./gameMode";

export interface ConnectedGamepadInfo {
  id: string;
  name: string;
  index: number;
  source: "android" | "web";
}

export interface NativeGamepadSnapshot {
  deviceId: number;
  name: string;
  padIndex: number;
  buttons: number; // XInput bitmask
  lt: number; // 0..255
  rt: number; // 0..255
  lx: number; // -32768..32767
  ly: number; // -32768..32767 (up is positive!)
  rx: number; // -32768..32767
  ry: number; // -32768..32767 (up is positive!)
  connected: boolean;
}

export interface GamepadSink {
  sendGamepadState: (gp: GamepadStatePayload, reliable?: boolean) => void;
  sendKey: (code: string, pressed: boolean) => void;
  sendMouseButton: (button: MouseButton, pressed: boolean) => void;
  sendMouseMoveRel: (dx: number, dy: number) => void;
}

declare global {
  interface Window {
    __onNativeGamepadState?: (snap: NativeGamepadSnapshot) => void;
    AndroidLiteDeskGamepad?: {
      vibrate?: (padIndex: number, largeMotor: number, smallMotor: number) => void;
      listGamepadsJson?: () => string;
    };
  }
}

const BUTTON_TO_KBM_MAP: Array<
  | { mask: number; kind: "key"; code: string }
  | { mask: number; kind: "mouse"; button: MouseButton }
> = [
  { mask: XINPUT_BUTTONS.A, kind: "key", code: "Space" },
  { mask: XINPUT_BUTTONS.B, kind: "key", code: "ControlLeft" },
  { mask: XINPUT_BUTTONS.X, kind: "key", code: "KeyR" },
  { mask: XINPUT_BUTTONS.Y, kind: "key", code: "KeyF" },
  { mask: XINPUT_BUTTONS.LB, kind: "key", code: "KeyQ" },
  { mask: XINPUT_BUTTONS.RB, kind: "key", code: "KeyE" },
  { mask: XINPUT_BUTTONS.LEFT_THUMB, kind: "key", code: "ShiftLeft" },
  { mask: XINPUT_BUTTONS.RIGHT_THUMB, kind: "key", code: "KeyV" },
  { mask: XINPUT_BUTTONS.START, kind: "key", code: "Escape" },
  { mask: XINPUT_BUTTONS.BACK, kind: "key", code: "Tab" },
  { mask: XINPUT_BUTTONS.DPAD_UP, kind: "key", code: "Digit1" },
  { mask: XINPUT_BUTTONS.DPAD_RIGHT, kind: "key", code: "Digit2" },
  { mask: XINPUT_BUTTONS.DPAD_DOWN, kind: "key", code: "Digit3" },
  { mask: XINPUT_BUTTONS.DPAD_LEFT, kind: "key", code: "Digit4" },
];

function applyAxisDeadzone(raw: number, deadzone: number): number {
  const abs = Math.abs(raw);
  if (abs < deadzone) return 0;
  const scaled = (abs - deadzone) / Math.max(0.01, 1 - deadzone);
  return Math.sign(raw) * Math.min(1, scaled);
}

/**
 * Normalizes a W3C standard Gamepad (Xbox, DualSense, Switch Pro, XInput third-party)
 * into LiteDesk's 16-byte XInput `GamepadStatePayload`.
 */
export function normalizeWebGamepad(
  gp: Gamepad,
  padIndex: number,
  deadzone: number
): GamepadStatePayload {
  const b = (i: number) => Boolean(gp.buttons[i]?.pressed);
  const val = (i: number) => gp.buttons[i]?.value ?? 0;

  let buttons = 0;
  if (b(0)) buttons |= XINPUT_BUTTONS.A;
  if (b(1)) buttons |= XINPUT_BUTTONS.B;
  if (b(2)) buttons |= XINPUT_BUTTONS.X;
  if (b(3)) buttons |= XINPUT_BUTTONS.Y;
  if (b(4)) buttons |= XINPUT_BUTTONS.LB;
  if (b(5)) buttons |= XINPUT_BUTTONS.RB;
  if (b(8)) buttons |= XINPUT_BUTTONS.BACK;
  if (b(9)) buttons |= XINPUT_BUTTONS.START;
  if (b(10)) buttons |= XINPUT_BUTTONS.LEFT_THUMB;
  if (b(11)) buttons |= XINPUT_BUTTONS.RIGHT_THUMB;
  if (b(12)) buttons |= XINPUT_BUTTONS.DPAD_UP;
  if (b(13)) buttons |= XINPUT_BUTTONS.DPAD_DOWN;
  if (b(14)) buttons |= XINPUT_BUTTONS.DPAD_LEFT;
  if (b(15)) buttons |= XINPUT_BUTTONS.DPAD_RIGHT;
  if (b(16)) buttons |= XINPUT_BUTTONS.GUIDE;

  const lt = Math.round(Math.max(0, Math.min(1, val(6))) * 255);
  const rt = Math.round(Math.max(0, Math.min(1, val(7))) * 255);

  const lxNorm = applyAxisDeadzone(gp.axes[0] ?? 0, deadzone);
  // W3C Gamepad Y axis is negative-up; XInput Y axis is positive-up!
  const lyNorm = applyAxisDeadzone(-(gp.axes[1] ?? 0), deadzone);
  const rxNorm = applyAxisDeadzone(gp.axes[2] ?? 0, deadzone);
  const ryNorm = applyAxisDeadzone(-(gp.axes[3] ?? 0), deadzone);

  return {
    padIndex: Math.max(0, Math.min(3, padIndex)),
    buttons,
    lt,
    rt,
    lx: Math.round(lxNorm * 32767),
    ly: Math.round(lyNorm * 32767),
    rx: Math.round(rxNorm * 32767),
    ry: Math.round(ryNorm * 32767),
  };
}

/**
 * Universal Physical Gamepad Manager supporting:
 * 1. Native Android InputDevice bridge (`window.__onNativeGamepadState`, works with Xbox/PS/Switch/third-party Bluetooth/USB pads)
 * 2. Browser W3C Gamepad API (`navigator.getGamepads()`)
 * 3. Seamless switching between native ViGEmBus Xbox 360 passthrough and driverless KB/M mapping mode!
 */
export class UniversalGamepadManager {
  private rafId: number | null = null;
  private nativePads = new Map<number, NativeGamepadSnapshot>();
  private lastSentX360 = new Map<number, string>();
  private heldKbmKeys = new Set<string>();
  private heldKbmMouse = new Set<MouseButton>();
  private lastConnectedSig = "";

  private enabled = false;
  private outputMode: GamepadOutputMode = "auto";
  private hostHasVigem = false;
  private deadzone = 0.16;
  private lookSensitivity = 14;
  private autoSprint = true;
  private rumbleEnabled = true;

  constructor(
    private readonly sink: GamepadSink,
    private readonly onConnectedChange: (pads: ConnectedGamepadInfo[]) => void
  ) {}

  configure(opts: {
    enabled: boolean;
    outputMode: GamepadOutputMode;
    hostHasVigem: boolean;
    deadzone: number;
    lookSensitivity: number;
    autoSprint: boolean;
    rumbleEnabled: boolean;
  }): void {
    const prevEffective = this.resolveEffectiveMode();
    this.enabled = opts.enabled;
    this.outputMode = opts.outputMode;
    this.hostHasVigem = opts.hostHasVigem;
    this.deadzone = opts.deadzone;
    this.lookSensitivity = opts.lookSensitivity;
    this.autoSprint = opts.autoSprint;
    this.rumbleEnabled = opts.rumbleEnabled;
    const nextEffective = this.resolveEffectiveMode();

    if (!this.enabled || prevEffective !== nextEffective) {
      this.releaseAllOutputs();
    }
  }

  resolveEffectiveMode(): "x360" | "kbm" {
    if (this.outputMode === "x360") return "x360";
    if (this.outputMode === "kbm") return "kbm";
    return this.hostHasVigem ? "x360" : "kbm";
  }

  start(): void {
    if (this.rafId !== null) return;

    // Seed native Android connected gamepads if already paired before WebView loaded
    try {
      const json = window.AndroidLiteDeskGamepad?.listGamepadsJson?.();
      if (json) {
        const list = JSON.parse(json) as Array<{
          deviceId: number;
          name: string;
          padIndex: number;
        }>;
        for (const item of list) {
          this.nativePads.set(item.padIndex, {
            deviceId: item.deviceId,
            name: item.name,
            padIndex: item.padIndex,
            buttons: 0,
            lt: 0,
            rt: 0,
            lx: 0,
            ly: 0,
            rx: 0,
            ry: 0,
            connected: true,
          });
        }
      }
    } catch {
      // Ignore bridge parse errors
    }

    window.__onNativeGamepadState = (snap) => {
      if (!snap.connected) {
        this.nativePads.delete(snap.padIndex);
        this.releaseAllOutputs();
      } else {
        this.nativePads.set(snap.padIndex, snap);
      }
      this.notifyConnectedList();
    };

    const onWebChange = () => this.notifyConnectedList();
    window.addEventListener("gamepadconnected", onWebChange);
    window.addEventListener("gamepaddisconnected", onWebChange);
    (this as unknown as { _cleanupEvents?: () => void })._cleanupEvents = () => {
      window.removeEventListener("gamepadconnected", onWebChange);
      window.removeEventListener("gamepaddisconnected", onWebChange);
    };

    this.notifyConnectedList();
    const tick = () => {
      this.pollOnce();
      this.rafId = window.requestAnimationFrame(tick);
    };
    this.rafId = window.requestAnimationFrame(tick);
  }

  stop(): void {
    if (this.rafId !== null) {
      window.cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    if (window.__onNativeGamepadState) {
      delete window.__onNativeGamepadState;
    }
    const cleanup = (this as unknown as { _cleanupEvents?: () => void })
      ._cleanupEvents;
    cleanup?.();
    this.releaseAllOutputs();
  }

  triggerRumble(padIndex: number, largeMotor: number, smallMotor: number): void {
    if (!this.rumbleEnabled) return;
    // 1. Native Android controller / phone haptic rumble
    try {
      window.AndroidLiteDeskGamepad?.vibrate?.(padIndex, largeMotor, smallMotor);
    } catch {
      // Ignore
    }
    // 2. Web Gamepad vibrationActuator (Chrome / Edge / WebView)
    try {
      const pads = navigator.getGamepads?.() ?? [];
      const pad = pads[padIndex] as
        | (Gamepad & {
            vibrationActuator?: {
              playEffect?: (
                type: string,
                params: Record<string, number>
              ) => Promise<void>;
            };
          })
        | null;
      if (pad?.vibrationActuator?.playEffect) {
        void pad.vibrationActuator
          .playEffect("dual-rumble", {
            startDelay: 0,
            duration: largeMotor > 0 || smallMotor > 0 ? 180 : 0,
            strongMagnitude: Math.min(1, largeMotor / 255),
            weakMagnitude: Math.min(1, smallMotor / 255),
          })
          .catch(() => {});
      }
    } catch {
      // Ignore unsupported vibration API
    }
  }

  releaseAllOutputs(): void {
    for (const k of this.heldKbmKeys) {
      this.sink.sendKey(k, false);
    }
    this.heldKbmKeys.clear();
    for (const m of this.heldKbmMouse) {
      this.sink.sendMouseButton(m, false);
    }
    this.heldKbmMouse.clear();
    for (const padIdx of this.lastSentX360.keys()) {
      this.sink.sendGamepadState(
        {
          padIndex: padIdx,
          buttons: 0,
          lt: 0,
          rt: 0,
          lx: 0,
          ly: 0,
          rx: 0,
          ry: 0,
        },
        true
      );
    }
    this.lastSentX360.clear();
  }

  private getConnectedList(): ConnectedGamepadInfo[] {
    const out: ConnectedGamepadInfo[] = [];
    for (const snap of this.nativePads.values()) {
      out.push({
        id: `android-${snap.deviceId}`,
        name: snap.name || `手柄 ${snap.padIndex + 1}`,
        index: snap.padIndex,
        source: "android",
      });
    }
    if (out.length === 0 && typeof navigator !== "undefined" && navigator.getGamepads) {
      const pads = navigator.getGamepads();
      let slot = 0;
      for (const p of pads) {
        if (p && p.connected) {
          out.push({
            id: `web-${p.index}`,
            name: p.id || `Gamepad ${slot + 1}`,
            index: slot,
            source: "web",
          });
          slot += 1;
        }
      }
    }
    return out;
  }

  private notifyConnectedList(): void {
    const list = this.getConnectedList();
    const sig = list.map((p) => `${p.id}:${p.name}`).join("|");
    if (sig !== this.lastConnectedSig) {
      this.lastConnectedSig = sig;
      this.onConnectedChange(list);
    }
  }

  private pollOnce(): void {
    this.notifyConnectedList();
    if (!this.enabled) return;

    const snapshots: GamepadStatePayload[] = [];
    if (this.nativePads.size > 0) {
      for (const snap of this.nativePads.values()) {
        const lx = Math.round(
          applyAxisDeadzone(snap.lx / 32767, this.deadzone) * 32767
        );
        const ly = Math.round(
          applyAxisDeadzone(snap.ly / 32767, this.deadzone) * 32767
        );
        const rx = Math.round(
          applyAxisDeadzone(snap.rx / 32767, this.deadzone) * 32767
        );
        const ry = Math.round(
          applyAxisDeadzone(snap.ry / 32767, this.deadzone) * 32767
        );
        snapshots.push({
          padIndex: snap.padIndex,
          buttons: snap.buttons,
          lt: snap.lt,
          rt: snap.rt,
          lx,
          ly,
          rx,
          ry,
        });
      }
    } else if (typeof navigator !== "undefined" && navigator.getGamepads) {
      const pads = navigator.getGamepads();
      let slot = 0;
      for (const p of pads) {
        if (p && p.connected && slot < 4) {
          snapshots.push(normalizeWebGamepad(p, slot, this.deadzone));
          slot += 1;
        }
      }
    }

    if (snapshots.length === 0) return;

    const effectiveMode = this.resolveEffectiveMode();
    if (effectiveMode === "x360") {
      for (const gp of snapshots) {
        const sig = `${gp.buttons}|${gp.lt}|${gp.rt}|${gp.lx}|${gp.ly}|${gp.rx}|${gp.ry}`;
        if (this.lastSentX360.get(gp.padIndex) !== sig) {
          this.lastSentX360.set(gp.padIndex, sig);
          const isZero =
            gp.buttons === 0 &&
            gp.lt === 0 &&
            gp.rt === 0 &&
            gp.lx === 0 &&
            gp.ly === 0 &&
            gp.rx === 0 &&
            gp.ry === 0;
          this.sink.sendGamepadState(gp, isZero);
        }
      }
      return;
    }

    // Universal driverless KB/M mapping mode (uses primary pad 0)
    const primary = snapshots[0];
    // Convert XInput positive-up ly back to screen negative-up for WASD helper
    const nextKeys = computeWasdKeysFromStick(
      primary.lx / 32767,
      -(primary.ly / 32767),
      0.15,
      this.autoSprint
    );
    const nextMouse = new Set<MouseButton>();
    if (primary.rt >= 90) nextMouse.add("left");
    if (primary.lt >= 90) nextMouse.add("right");

    for (const mapping of BUTTON_TO_KBM_MAP) {
      if ((primary.buttons & mapping.mask) !== 0) {
        if (mapping.kind === "key") nextKeys.add(mapping.code);
        else nextMouse.add(mapping.button);
      }
    }

    // Diff keyboard keys
    for (const k of this.heldKbmKeys) {
      if (!nextKeys.has(k)) this.sink.sendKey(k, false);
    }
    for (const k of nextKeys) {
      if (!this.heldKbmKeys.has(k)) this.sink.sendKey(k, true);
    }
    this.heldKbmKeys = nextKeys;

    // Diff mouse buttons
    for (const m of this.heldKbmMouse) {
      if (!nextMouse.has(m)) this.sink.sendMouseButton(m, false);
    }
    for (const m of nextMouse) {
      if (!this.heldKbmMouse.has(m)) this.sink.sendMouseButton(m, true);
    }
    this.heldKbmMouse = nextMouse;

    // Right stick -> smooth relative camera look
    const rxF = primary.rx / 32767;
    const ryF = primary.ry / 32767;
    if (Math.abs(rxF) > 0.01 || Math.abs(ryF) > 0.01) {
      // Non-linear response curve for precision small aim + snappy full turn
      const curve = (v: number) => Math.sign(v) * Math.pow(Math.abs(v), 1.45);
      const dx = Math.round(curve(rxF) * this.lookSensitivity);
      const dy = Math.round(-curve(ryF) * this.lookSensitivity);
      if (dx !== 0 || dy !== 0) {
        this.sink.sendMouseMoveRel(dx, dy);
      }
    }
  }
}
