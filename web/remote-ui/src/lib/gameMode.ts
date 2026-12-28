import type { MouseButton } from "../types/protocol";

export type GamePresetId = "fps" | "arpg" | "moba" | "minimal";
export type JoystickOutputMode = "wasd" | "analog_x360";
export type GamepadOutputMode = "auto" | "x360" | "kbm";

export type VirtualControlAction =
  | { kind: "key"; code: string }
  | { kind: "mouse"; button: MouseButton }
  | { kind: "joystick" };

export interface VirtualGameControl {
  id: string;
  label: string;
  subLabel?: string;
  /** Horizontal center position as percentage of viewport width (0..100). */
  xPct: number;
  /** Vertical center position as percentage of viewport height (0..100). */
  yPct: number;
  /** Diameter in CSS pixels (>= 48 for comfortable thumb touch). */
  sizePx: number;
  action: VirtualControlAction;
  accent?: "primary" | "danger" | "warn" | "neutral";
}

export interface GameModePreset {
  id: GamePresetId;
  name: string;
  description: string;
  controls: VirtualGameControl[];
}

export interface GameModeSettings {
  presetId: GamePresetId;
  opacity: number; // 0.25..0.95
  cameraSensitivity: number; // 0.4..3.0
  dynamicJoystick: boolean; // UU Remote style: touch anywhere in left zone anchors stick center
  autoSprintOuterRing: boolean; // Push stick > 88% holds ShiftLeft automatically
  joystickOutputMode: JoystickOutputMode;
  gamepadOutputMode: GamepadOutputMode;
  gamepadDeadzone: number; // 0.08..0.35
  gamepadLookSensitivity: number; // 4..30 px per frame at full deflection
  gamepadRumbleEnabled: boolean;
  /** Auto-switch Game Mode open area to direct menu tapping when host Windows cursor is visible. */
  autoMenuCursorMode: boolean;
  /** Hold AltLeft automatically when manually toggling Menu Direct-Tap mode (for Genshin/WuWa). */
  menuModeHoldAlt: boolean;
  /** Initial touch movement deadzone (CSS px) before rotating 3D camera (prevents tap micro-jitter). */
  cameraDeadzonePx: number;
  customLayouts: Partial<Record<GamePresetId, VirtualGameControl[]>>;
}

const STORAGE_KEY = "litedesk_game_mode_v1";

export const BUILTIN_GAME_PRESETS: Record<GamePresetId, GameModePreset> = {
  fps: {
    id: "fps",
    name: "FPS 射击",
    description: "动态 WASD 摇杆 + 滑屏瞄准 + 开火/开镜/跳/蹲/换弹",
    controls: [
      { id: "joy_wasd", label: "WASD", xPct: 16, yPct: 70, sizePx: 132, action: { kind: "joystick" } },
      { id: "fire", label: "开火", subLabel: "左键", xPct: 86, yPct: 72, sizePx: 72, action: { kind: "mouse", button: "left" }, accent: "danger" },
      { id: "fire_left", label: "左开火", subLabel: "左键", xPct: 14, yPct: 36, sizePx: 58, action: { kind: "mouse", button: "left" }, accent: "danger" },
      { id: "aim", label: "开镜", subLabel: "右键", xPct: 88, yPct: 48, sizePx: 60, action: { kind: "mouse", button: "right" }, accent: "primary" },
      { id: "jump", label: "跳", subLabel: "Space", xPct: 75, yPct: 82, sizePx: 56, action: { kind: "key", code: "Space" } },
      { id: "crouch", label: "蹲", subLabel: "Ctrl", xPct: 65, yPct: 84, sizePx: 52, action: { kind: "key", code: "ControlLeft" } },
      { id: "reload", label: "R", subLabel: "换弹", xPct: 75, yPct: 61, sizePx: 52, action: { kind: "key", code: "KeyR" }, accent: "warn" },
      { id: "interact", label: "F", subLabel: "拾取", xPct: 66, yPct: 63, sizePx: 50, action: { kind: "key", code: "KeyF" } },
      { id: "bag", label: "Tab", subLabel: "背包", xPct: 28, yPct: 22, sizePx: 48, action: { kind: "key", code: "Tab" } },
      { id: "esc", label: "Esc", xPct: 92, yPct: 20, sizePx: 48, action: { kind: "key", code: "Escape" } },
    ],
  },
  arpg: {
    id: "arpg",
    name: "动作 RPG",
    description: "适合原神/黑神话/鸣潮：WASD 走位 + 普攻/闪避/Q/E/F/1-3",
    controls: [
      { id: "joy_wasd", label: "WASD", xPct: 16, yPct: 70, sizePx: 132, action: { kind: "joystick" } },
      { id: "atk", label: "普攻", subLabel: "左键", xPct: 87, yPct: 74, sizePx: 72, action: { kind: "mouse", button: "left" }, accent: "danger" },
      { id: "dodge", label: "闪避", subLabel: "右键", xPct: 75, yPct: 83, sizePx: 58, action: { kind: "mouse", button: "right" }, accent: "primary" },
      { id: "jump", label: "跳", subLabel: "Space", xPct: 89, yPct: 52, sizePx: 54, action: { kind: "key", code: "Space" } },
      { id: "skill_e", label: "E", subLabel: "战技", xPct: 77, yPct: 60, sizePx: 56, action: { kind: "key", code: "KeyE" }, accent: "primary" },
      { id: "skill_q", label: "Q", subLabel: "大招", xPct: 67, yPct: 71, sizePx: 56, action: { kind: "key", code: "KeyQ" }, accent: "warn" },
      { id: "interact", label: "F", subLabel: "交互", xPct: 68, yPct: 48, sizePx: 50, action: { kind: "key", code: "KeyF" } },
      { id: "char1", label: "1", xPct: 92, yPct: 24, sizePx: 46, action: { kind: "key", code: "Digit1" } },
      { id: "char2", label: "2", xPct: 84, yPct: 24, sizePx: 46, action: { kind: "key", code: "Digit2" } },
      { id: "char3", label: "3", xPct: 76, yPct: 24, sizePx: 46, action: { kind: "key", code: "Digit3" } },
    ],
  },
  moba: {
    id: "moba",
    name: "MOBA / 策略",
    description: "左侧摇杆 + Q/W/E/R 技能弧形键位 + D/F/A/B + 右键移动",
    controls: [
      { id: "joy_wasd", label: "WASD", xPct: 15, yPct: 72, sizePx: 126, action: { kind: "joystick" } },
      { id: "rmove", label: "移动", subLabel: "右键", xPct: 88, yPct: 76, sizePx: 68, action: { kind: "mouse", button: "right" }, accent: "primary" },
      { id: "skill_q", label: "Q", xPct: 68, yPct: 84, sizePx: 54, action: { kind: "key", code: "KeyQ" } },
      { id: "skill_w", label: "W", xPct: 72, yPct: 65, sizePx: 54, action: { kind: "key", code: "KeyW" } },
      { id: "skill_e", label: "E", xPct: 81, yPct: 52, sizePx: 54, action: { kind: "key", code: "KeyE" } },
      { id: "skill_r", label: "R", xPct: 91, yPct: 44, sizePx: 58, action: { kind: "key", code: "KeyR" }, accent: "danger" },
      { id: "sum_d", label: "D", xPct: 58, yPct: 84, sizePx: 48, action: { kind: "key", code: "KeyD" }, accent: "warn" },
      { id: "sum_f", label: "F", xPct: 58, yPct: 67, sizePx: 48, action: { kind: "key", code: "KeyF" }, accent: "warn" },
      { id: "recall", label: "B", subLabel: "回城", xPct: 48, yPct: 84, sizePx: 48, action: { kind: "key", code: "KeyB" } },
    ],
  },
  minimal: {
    id: "minimal",
    name: "极简 WASD",
    description: "仅保留摇杆 + 左右键 + 空格/Shift/Esc，最大视野面积",
    controls: [
      { id: "joy_wasd", label: "WASD", xPct: 16, yPct: 72, sizePx: 132, action: { kind: "joystick" } },
      { id: "lmb", label: "左键", xPct: 87, yPct: 74, sizePx: 66, action: { kind: "mouse", button: "left" }, accent: "primary" },
      { id: "rmb", label: "右键", xPct: 87, yPct: 50, sizePx: 56, action: { kind: "mouse", button: "right" } },
      { id: "space", label: "Space", xPct: 74, yPct: 82, sizePx: 54, action: { kind: "key", code: "Space" } },
      { id: "shift", label: "Shift", xPct: 16, yPct: 36, sizePx: 52, action: { kind: "key", code: "ShiftLeft" } },
      { id: "esc", label: "Esc", xPct: 92, yPct: 20, sizePx: 48, action: { kind: "key", code: "Escape" } },
    ],
  },
};

export const QUICK_ADD_KEYS: Array<{ label: string; action: VirtualControlAction }> = [
  { label: "Space 空格", action: { kind: "key", code: "Space" } },
  { label: "Shift 冲刺", action: { kind: "key", code: "ShiftLeft" } },
  { label: "Ctrl 蹲伏", action: { kind: "key", code: "ControlLeft" } },
  { label: "E 键", action: { kind: "key", code: "KeyE" } },
  { label: "Q 键", action: { kind: "key", code: "KeyQ" } },
  { label: "F 键", action: { kind: "key", code: "KeyF" } },
  { label: "R 键", action: { kind: "key", code: "KeyR" } },
  { label: "G 键", action: { kind: "key", code: "KeyG" } },
  { label: "C 键", action: { kind: "key", code: "KeyC" } },
  { label: "Z 键", action: { kind: "key", code: "KeyZ" } },
  { label: "X 键", action: { kind: "key", code: "KeyX" } },
  { label: "Tab 键", action: { kind: "key", code: "Tab" } },
  { label: "Esc 键", action: { kind: "key", code: "Escape" } },
  { label: "Enter 回车", action: { kind: "key", code: "Enter" } },
  { label: "数字 1", action: { kind: "key", code: "Digit1" } },
  { label: "数字 2", action: { kind: "key", code: "Digit2" } },
  { label: "数字 3", action: { kind: "key", code: "Digit3" } },
  { label: "数字 4", action: { kind: "key", code: "Digit4" } },
  { label: "鼠标左键", action: { kind: "mouse", button: "left" } },
  { label: "鼠标右键", action: { kind: "mouse", button: "right" } },
  { label: "鼠标中键", action: { kind: "mouse", button: "middle" } },
];

export function defaultGameModeSettings(): GameModeSettings {
  return {
    presetId: "fps",
    opacity: 0.68,
    cameraSensitivity: 1.25,
    dynamicJoystick: true,
    autoSprintOuterRing: true,
    joystickOutputMode: "wasd",
    gamepadOutputMode: "auto",
    gamepadDeadzone: 0.16,
    gamepadLookSensitivity: 14,
    gamepadRumbleEnabled: true,
    autoMenuCursorMode: true,
    menuModeHoldAlt: false,
    cameraDeadzonePx: 7,
    customLayouts: {},
  };
}

export function loadGameModeSettings(): GameModeSettings {
  const base = defaultGameModeSettings();
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return base;
    const parsed = JSON.parse(raw) as Partial<GameModeSettings>;
    return {
      ...base,
      ...parsed,
      presetId:
        parsed.presetId && parsed.presetId in BUILTIN_GAME_PRESETS
          ? parsed.presetId
          : base.presetId,
      opacity:
        typeof parsed.opacity === "number"
          ? Math.max(0.2, Math.min(0.95, parsed.opacity))
          : base.opacity,
      cameraSensitivity:
        typeof parsed.cameraSensitivity === "number"
          ? Math.max(0.4, Math.min(3.0, parsed.cameraSensitivity))
          : base.cameraSensitivity,
      gamepadDeadzone:
        typeof parsed.gamepadDeadzone === "number"
          ? Math.max(0.06, Math.min(0.4, parsed.gamepadDeadzone))
          : base.gamepadDeadzone,
      gamepadLookSensitivity:
        typeof parsed.gamepadLookSensitivity === "number"
          ? Math.max(4, Math.min(32, parsed.gamepadLookSensitivity))
          : base.gamepadLookSensitivity,
      autoMenuCursorMode:
        typeof parsed.autoMenuCursorMode === "boolean"
          ? parsed.autoMenuCursorMode
          : base.autoMenuCursorMode,
      menuModeHoldAlt:
        typeof parsed.menuModeHoldAlt === "boolean"
          ? parsed.menuModeHoldAlt
          : base.menuModeHoldAlt,
      cameraDeadzonePx:
        typeof parsed.cameraDeadzonePx === "number"
          ? Math.max(0, Math.min(18, Math.round(parsed.cameraDeadzonePx)))
          : base.cameraDeadzonePx,
      customLayouts: parsed.customLayouts ?? {},
    };
  } catch {
    return base;
  }
}

export function saveGameModeSettings(settings: GameModeSettings): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // Ignore storage quota errors
  }
}

export function getActiveControls(settings: GameModeSettings): VirtualGameControl[] {
  const custom = settings.customLayouts[settings.presetId];
  if (custom && custom.length > 0) {
    return custom;
  }
  return BUILTIN_GAME_PRESETS[settings.presetId].controls;
}

/**
 * Converts normalized 2D stick deflection `(nx, ny)` in `[-1..1]` (positive `ny` = down on screen,
 * negative `ny` = up on screen) into 8-direction WASD + optional outer-ring Shift keys.
 */
export function computeWasdKeysFromStick(
  nx: number,
  ny: number,
  deadzone = 0.22,
  autoSprint = false
): Set<string> {
  const mag = Math.hypot(nx, ny);
  const keys = new Set<string>();
  if (mag < deadzone) return keys;

  // Screen coordinates: up is ny < 0, right is nx > 0.
  const angleDeg = (Math.atan2(-ny, nx) * 180) / Math.PI; // -180..180, 0=right, 90=up
  if (angleDeg >= 22.5 && angleDeg <= 157.5) keys.add("KeyW");
  if (angleDeg <= -22.5 && angleDeg >= -157.5) keys.add("KeyS");
  if (angleDeg >= -67.5 && angleDeg <= 67.5) keys.add("KeyD");
  if (angleDeg >= 112.5 || angleDeg <= -112.5) keys.add("KeyA");

  if (autoSprint && mag >= 0.88 && keys.has("KeyW")) {
    keys.add("ShiftLeft");
  }
  return keys;
}
