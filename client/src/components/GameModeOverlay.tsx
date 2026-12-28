import React, { useCallback, useEffect, useRef, useState } from "react";
import type { MouseButton } from "../types/protocol";
import type { RemoteSessionController } from "../lib/webrtcSession";
import {
  BUILTIN_GAME_PRESETS,
  QUICK_ADD_KEYS,
  computeWasdKeysFromStick,
  getActiveControls,
  type GameModeSettings,
  type GamePresetId,
  type VirtualControlAction,
  type VirtualGameControl,
} from "../lib/gameMode";
import type { ConnectedGamepadInfo } from "../lib/gamepadManager";

interface Props {
  session: RemoteSessionController;
  enabled: boolean;
  canControlMouse: boolean;
  canControlKeyboard: boolean;
  hostHasVigem: boolean;
  remoteCursorVisible: boolean | null;
  settings: GameModeSettings;
  connectedGamepads: ConnectedGamepadInfo[];
  onChangeSettings: (next: GameModeSettings) => void;
  onExitGameMode: () => void;
  onNotify: (msg: string) => void;
}

const PRESET_ORDER: GamePresetId[] = ["fps", "arpg", "moba", "minimal"];
const MIN_VIRTUAL_HOLD_MS = 65;
const CAMERA_TRANSITION_GUARD_MS = 160;
const MAX_CAMERA_STEP_PX = 95;

function cloneSettings(src: GameModeSettings): GameModeSettings {
  const customLayouts: GameModeSettings["customLayouts"] = {};
  for (const [k, list] of Object.entries(src.customLayouts)) {
    if (list) {
      customLayouts[k as GamePresetId] = list.map((c) => ({
        ...c,
        action: { ...c.action },
      }));
    }
  }
  return { ...src, customLayouts };
}

/**
 * Computes exact rendered video rect inside `object-fit: contain` `.remote-video`
 * so direct menu taps map 1:1 to in-game UI icons even on ultrawide phones with letterbox bars.
 */
function getRemoteVideoRect(fallbackEl: HTMLElement | null): DOMRect | null {
  const video = document.querySelector(".remote-video") as HTMLVideoElement | null;
  if (video) {
    const box = video.getBoundingClientRect();
    const vw = video.videoWidth || 1920;
    const vh = video.videoHeight || 1080;
    if (box.width > 10 && box.height > 10) {
      const boxRatio = box.width / box.height;
      const vidRatio = vw / Math.max(1, vh);
      if (vidRatio > boxRatio) {
        const renderedH = box.width / vidRatio;
        const offsetY = (box.height - renderedH) / 2;
        return new DOMRect(box.left, box.top + offsetY, box.width, renderedH);
      } else {
        const renderedW = box.height * vidRatio;
        const offsetX = (box.width - renderedW) / 2;
        return new DOMRect(box.left + offsetX, box.top, renderedW, box.height);
      }
    }
  }
  return fallbackEl ? fallbackEl.getBoundingClientRect() : null;
}

export const GameModeOverlay: React.FC<Props> = ({
  session,
  enabled,
  canControlMouse,
  canControlKeyboard,
  hostHasVigem,
  remoteCursorVisible,
  settings,
  connectedGamepads,
  onChangeSettings,
  onExitGameMode,
  onNotify,
}) => {
  const [showSettingsModal, setShowSettingsModal] = useState(false);
  const [editMode, setEditMode] = useState(false);
  const [manualMenuMode, setManualMenuMode] = useState(false);
  const [suppressAutoMenu, setSuppressAutoMenu] = useState(false);
  const [draftSettings, setDraftSettings] = useState<GameModeSettings>(() =>
    cloneSettings(settings)
  );
  const [selectedControlId, setSelectedControlId] = useState<string | null>(
    null
  );
  const [pressedIds, setPressedIds] = useState<Record<string, boolean>>({});
  const [stickUi, setStickUi] = useState<{
    active: boolean;
    originX: number;
    originY: number;
    dx: number;
    dy: number;
    activeKeys: string[];
  }>({ active: false, originX: 0, originY: 0, dx: 0, dy: 0, activeKeys: [] });

  const overlayRef = useRef<HTMLDivElement | null>(null);
  const stickPointerIdRef = useRef<number | null>(null);
  const stickOriginRef = useRef({ x: 0, y: 0, radius: 56 });
  const heldStickKeysRef = useRef<Set<string>>(new Set());

  // 3D camera pointer with deadzone & anti-jerk guard window
  const cameraPointerIdRef = useRef<number | null>(null);
  const cameraOriginRef = useRef({ x: 0, y: 0 });
  const cameraPastDeadzoneRef = useRef(false);
  const cameraLastRef = useRef({ x: 0, y: 0 });
  const cameraFracRef = useRef({ x: 0, y: 0 });
  const cameraGuardUntilRef = useRef<number>(0);

  // Menu Direct-Tap pointer (sends exact absolute clicks/drags, zero camera spin)
  const menuPointerIdRef = useRef<number | null>(null);
  const menuDownAtRef = useRef<number>(0);
  const menuLastMoveSentRef = useRef<number>(0);
  const menuReleaseTimerRef = useRef<number | null>(null);
  const altHeldByMenuRef = useRef(false);
  const prevMenuTapModeRef = useRef(false);

  const buttonPointersRef = useRef<
    Map<
      number,
      { controlId: string; action: VirtualControlAction; downAt: number }
    >
  >(new Map());
  const pendingReleaseTimersRef = useRef<
    Map<string, { timer: number; action: VirtualControlAction }>
  >(new Map());
  const editDragRef = useRef<{
    pointerId: number;
    controlId: string;
  } | null>(null);

  const actionKey = (action: VirtualControlAction): string =>
    action.kind === "key"
      ? `key:${action.code}`
      : action.kind === "mouse"
        ? `mouse:${action.button}`
        : "joystick";

  const sendVirtualAction = useCallback(
    (action: VirtualControlAction, pressed: boolean) => {
      if (action.kind === "key" && canControlKeyboard) {
        session.sendKey(action.code, pressed);
      } else if (action.kind === "mouse" && canControlMouse) {
        session.sendMouseButton(action.button as MouseButton, pressed);
      }
    },
    [session, canControlKeyboard, canControlMouse]
  );

  const isDraftActive = showSettingsModal || editMode;
  const activeSettings = isDraftActive ? draftSettings : settings;
  const controls = getActiveControls(activeSettings);
  const joystickControl = controls.find((c) => c.action.kind === "joystick");

  const autoMenuActive =
    !isDraftActive &&
    !suppressAutoMenu &&
    settings.autoMenuCursorMode &&
    remoteCursorVisible === true;
  const isMenuTapMode = !isDraftActive && (manualMenuMode || autoMenuActive);

  // Clear one-time auto-menu suppression whenever host cursor hides again.
  useEffect(() => {
    if (remoteCursorVisible === false) {
      setSuppressAutoMenu(false);
    }
  }, [remoteCursorVisible]);

  const releaseMenuAltIfHeld = useCallback(() => {
    if (altHeldByMenuRef.current) {
      altHeldByMenuRef.current = false;
      session.sendKey("AltLeft", false);
    }
  }, [session]);

  const releaseAllVirtualInputs = useCallback(() => {
    if (menuReleaseTimerRef.current !== null) {
      window.clearTimeout(menuReleaseTimerRef.current);
      menuReleaseTimerRef.current = null;
      session.sendMouseButton("left", false);
    }
    if (menuPointerIdRef.current !== null) {
      menuPointerIdRef.current = null;
      session.sendMouseButton("left", false);
    }
    releaseMenuAltIfHeld();
    for (const entry of pendingReleaseTimersRef.current.values()) {
      window.clearTimeout(entry.timer);
      sendVirtualAction(entry.action, false);
    }
    pendingReleaseTimersRef.current.clear();
    for (const code of heldStickKeysRef.current) {
      session.sendKey(code, false);
    }
    heldStickKeysRef.current.clear();
    if (settings.joystickOutputMode === "analog_x360") {
      session.sendGamepadState(
        { padIndex: 0, buttons: 0, lt: 0, rt: 0, lx: 0, ly: 0, rx: 0, ry: 0 },
        true
      );
    }
    for (const entry of buttonPointersRef.current.values()) {
      sendVirtualAction(entry.action, false);
    }
    buttonPointersRef.current.clear();
    stickPointerIdRef.current = null;
    cameraPointerIdRef.current = null;
    cameraPastDeadzoneRef.current = false;
    setPressedIds({});
    setStickUi((s) =>
      s.active ? { ...s, active: false, dx: 0, dy: 0, activeKeys: [] } : s
    );
  }, [
    session,
    settings.joystickOutputMode,
    sendVirtualAction,
    releaseMenuAltIfHeld,
  ]);

  // Transition anti-jerk protection: whenever switching from Menu Direct-Tap back to 3D Camera
  // (e.g., player closed inventory/map/Esc menu or exited manual menu mode), discard 160ms of residual motion!
  useEffect(() => {
    const wasMenu = prevMenuTapModeRef.current;
    prevMenuTapModeRef.current = isMenuTapMode;

    if (wasMenu && !isMenuTapMode) {
      cameraPointerIdRef.current = null;
      cameraPastDeadzoneRef.current = false;
      cameraGuardUntilRef.current = performance.now() + CAMERA_TRANSITION_GUARD_MS;
    } else if (!wasMenu && isMenuTapMode) {
      // Entering menu mode: release held 3D camera / WASD stick cleanly so character doesn't keep running!
      cameraPointerIdRef.current = null;
      cameraPastDeadzoneRef.current = false;
      stickPointerIdRef.current = null;
      for (const code of heldStickKeysRef.current) {
        session.sendKey(code, false);
      }
      heldStickKeysRef.current.clear();
      setStickUi((s) =>
        s.active ? { ...s, active: false, dx: 0, dy: 0, activeKeys: [] } : s
      );
    }
  }, [isMenuTapMode, session]);

  // Optional auto-hold AltLeft when user manually enables Menu Direct-Tap (Genshin / WuWa quick cursor).
  useEffect(() => {
    if (!enabled || isDraftActive) {
      releaseMenuAltIfHeld();
      return;
    }
    if (manualMenuMode && settings.menuModeHoldAlt && canControlKeyboard) {
      if (!altHeldByMenuRef.current) {
        altHeldByMenuRef.current = true;
        session.sendKey("AltLeft", true);
      }
    } else if (altHeldByMenuRef.current) {
      releaseMenuAltIfHeld();
      cameraGuardUntilRef.current = performance.now() + CAMERA_TRANSITION_GUARD_MS;
    }
  }, [
    enabled,
    isDraftActive,
    manualMenuMode,
    settings.menuModeHoldAlt,
    canControlKeyboard,
    session,
    releaseMenuAltIfHeld,
  ]);

  useEffect(() => {
    if (!enabled || editMode || showSettingsModal) {
      releaseAllVirtualInputs();
    }
  }, [enabled, editMode, showSettingsModal, releaseAllVirtualInputs]);

  useEffect(() => {
    if (!enabled) {
      setShowSettingsModal(false);
      setEditMode(false);
      setManualMenuMode(false);
      setSelectedControlId(null);
    }
  }, [enabled]);

  useEffect(() => {
    const onBlur = () => releaseAllVirtualInputs();
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("blur", onBlur);
      releaseAllVirtualInputs();
    };
  }, [releaseAllVirtualInputs]);

  if (!enabled) return null;

  const toVideoNormalizedCoords = (clientX: number, clientY: number) => {
    const rect = getRemoteVideoRect(overlayRef.current);
    if (!rect || rect.width <= 0 || rect.height <= 0) {
      return { xNorm: 32768, yNorm: 32768 };
    }
    const nx = (clientX - rect.left) / rect.width;
    const ny = (clientY - rect.top) / rect.height;
    return {
      xNorm: Math.max(0, Math.min(65535, Math.round(nx * 65535))),
      yNorm: Math.max(0, Math.min(65535, Math.round(ny * 65535))),
    };
  };

  const openSettingsModal = () => {
    releaseAllVirtualInputs();
    setManualMenuMode(false);
    setDraftSettings(cloneSettings(settings));
    setSelectedControlId(null);
    setEditMode(false);
    setShowSettingsModal(true);
  };

  const cancelDraftAndClose = () => {
    setEditMode(false);
    setShowSettingsModal(false);
    setSelectedControlId(null);
    setDraftSettings(cloneSettings(settings));
  };

  const commitDraftAndSave = () => {
    const committed = cloneSettings(draftSettings);
    onChangeSettings(committed);
    setEditMode(false);
    setShowSettingsModal(false);
    setSelectedControlId(null);
    onNotify("游戏键位与设置已保存生效");
  };

  const enterDragEditFromSettings = () => {
    setShowSettingsModal(false);
    setEditMode(true);
    setSelectedControlId(null);
  };

  const returnToSettingsFromEdit = () => {
    setEditMode(false);
    setSelectedControlId(null);
    setShowSettingsModal(true);
  };

  const sendQuickEscTap = () => {
    if (!canControlKeyboard) return;
    session.sendKey("Escape", true);
    window.setTimeout(() => session.sendKey("Escape", false), MIN_VIRTUAL_HOLD_MS);
  };

  const updateStickVector = (clientX: number, clientY: number) => {
    const { x: ox, y: oy, radius } = stickOriginRef.current;
    const rawDx = clientX - ox;
    const rawDy = clientY - oy;
    const dist = Math.hypot(rawDx, rawDy);
    const clampedDist = Math.min(dist, radius);
    const ratio = dist > 0.001 ? clampedDist / dist : 0;
    const dx = rawDx * ratio;
    const dy = rawDy * ratio;
    const nx = dx / radius;
    const ny = dy / radius;

    if (
      settings.joystickOutputMode === "analog_x360" &&
      hostHasVigem &&
      canControlMouse &&
      canControlKeyboard
    ) {
      session.sendGamepadState({
        padIndex: 0,
        buttons: 0,
        lt: 0,
        rt: 0,
        lx: Math.round(nx * 32767),
        ly: Math.round(-ny * 32767),
        rx: 0,
        ry: 0,
      });
      setStickUi({
        active: true,
        originX: ox,
        originY: oy,
        dx,
        dy,
        activeKeys: dist > radius * 0.2 ? ["360°模拟"] : [],
      });
      return;
    }

    if (!canControlKeyboard) return;
    const nextKeys = computeWasdKeysFromStick(
      nx,
      ny,
      0.22,
      settings.autoSprintOuterRing
    );
    for (const k of heldStickKeysRef.current) {
      if (!nextKeys.has(k)) session.sendKey(k, false);
    }
    for (const k of nextKeys) {
      if (!heldStickKeysRef.current.has(k)) session.sendKey(k, true);
    }
    heldStickKeysRef.current = nextKeys;
    setStickUi({
      active: true,
      originX: ox,
      originY: oy,
      dx,
      dy,
      activeKeys: Array.from(nextKeys).map((k) =>
        k === "ShiftLeft" ? "⚡冲刺" : k.replace("Key", "")
      ),
    });
  };

  const handleZonePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (editMode || showSettingsModal) return;

    // 1. Menu Direct-Tap Mode (auto-triggered when host shows cursor, or manual toggle):
    //    Tap/drag anywhere directly clicks exact in-game UI coordinates without moving 3D camera!
    if (isMenuTapMode) {
      if (!canControlMouse || menuPointerIdRef.current !== null) return;
      e.preventDefault();
      e.stopPropagation();
      if (menuReleaseTimerRef.current !== null) {
        window.clearTimeout(menuReleaseTimerRef.current);
        menuReleaseTimerRef.current = null;
        session.sendMouseButton("left", false);
      }
      menuPointerIdRef.current = e.pointerId;
      menuDownAtRef.current = performance.now();
      menuLastMoveSentRef.current = performance.now();
      const { xNorm, yNorm } = toVideoNormalizedCoords(e.clientX, e.clientY);
      session.sendMouseButton("left", true, xNorm, yNorm);
      try {
        e.currentTarget.setPointerCapture(e.pointerId);
      } catch {
        // Ignore
      }
      return;
    }

    const rect = overlayRef.current?.getBoundingClientRect();
    if (!rect) return;
    const relX = (e.clientX - rect.left) / Math.max(1, rect.width);
    const relY = (e.clientY - rect.top) / Math.max(1, rect.height);

    // 2. Left lower zone activates dynamic floating joystick (UU Remote feel)
    if (
      settings.dynamicJoystick &&
      joystickControl &&
      relX < 0.45 &&
      relY > 0.28 &&
      stickPointerIdRef.current === null
    ) {
      e.preventDefault();
      e.stopPropagation();
      try {
        e.currentTarget.setPointerCapture(e.pointerId);
      } catch {
        // Ignore
      }
      stickPointerIdRef.current = e.pointerId;
      stickOriginRef.current = {
        x: e.clientX,
        y: e.clientY,
        radius: Math.max(44, joystickControl.sizePx * 0.45),
      };
      updateStickVector(e.clientX, e.clientY);
      return;
    }

    // 3. Right / open area controls 3D camera look via smooth relative mouse deltas
    //    (with transition guard window + start-of-touch deadzone + per-frame clamp!)
    if (canControlMouse && cameraPointerIdRef.current === null) {
      if (performance.now() < cameraGuardUntilRef.current) {
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      try {
        e.currentTarget.setPointerCapture(e.pointerId);
      } catch {
        // Ignore
      }
      cameraPointerIdRef.current = e.pointerId;
      cameraOriginRef.current = { x: e.clientX, y: e.clientY };
      cameraPastDeadzoneRef.current = settings.cameraDeadzonePx <= 0;
      cameraLastRef.current = { x: e.clientX, y: e.clientY };
      cameraFracRef.current = { x: 0, y: 0 };
    }
  };

  const handleZonePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (editDragRef.current && editDragRef.current.pointerId === e.pointerId) {
      const rect = overlayRef.current?.getBoundingClientRect();
      if (!rect) return;
      const xPct = Math.max(
        5,
        Math.min(95, ((e.clientX - rect.left) / Math.max(1, rect.width)) * 100)
      );
      const yPct = Math.max(
        12,
        Math.min(86, ((e.clientY - rect.top) / Math.max(1, rect.height)) * 100)
      );
      const dragId = editDragRef.current.controlId;
      setDraftSettings((prev) => {
        const list = getActiveControls(prev);
        const nextControls = list.map((c) =>
          c.id === dragId
            ? {
                ...c,
                xPct: Math.round(xPct * 10) / 10,
                yPct: Math.round(yPct * 10) / 10,
              }
            : c
        );
        return {
          ...prev,
          customLayouts: {
            ...prev.customLayouts,
            [prev.presetId]: nextControls,
          },
        };
      });
      return;
    }

    if (menuPointerIdRef.current === e.pointerId) {
      e.preventDefault();
      // Only send absolute drag updates while still in menu mode (never after menu closes & locks 3D camera!)
      if (!isMenuTapMode) return;
      const now = performance.now();
      if (now - menuLastMoveSentRef.current < 12) return;
      menuLastMoveSentRef.current = now;
      const { xNorm, yNorm } = toVideoNormalizedCoords(e.clientX, e.clientY);
      session.sendMouseMoveAbs(xNorm, yNorm);
      return;
    }

    if (stickPointerIdRef.current === e.pointerId) {
      e.preventDefault();
      updateStickVector(e.clientX, e.clientY);
      return;
    }

    if (cameraPointerIdRef.current === e.pointerId) {
      e.preventDefault();
      if (performance.now() < cameraGuardUntilRef.current) {
        cameraLastRef.current = { x: e.clientX, y: e.clientY };
        return;
      }
      if (!cameraPastDeadzoneRef.current) {
        const dist = Math.hypot(
          e.clientX - cameraOriginRef.current.x,
          e.clientY - cameraOriginRef.current.y
        );
        if (dist < settings.cameraDeadzonePx) {
          return;
        }
        // Crossed deadzone cleanly: re-anchor last position here so there is zero initial snap!
        cameraPastDeadzoneRef.current = true;
        cameraLastRef.current = { x: e.clientX, y: e.clientY };
        cameraFracRef.current = { x: 0, y: 0 };
        return;
      }

      const rawDx = Math.max(
        -MAX_CAMERA_STEP_PX,
        Math.min(
          MAX_CAMERA_STEP_PX,
          (e.clientX - cameraLastRef.current.x) * settings.cameraSensitivity * 1.5
        )
      );
      const rawDy = Math.max(
        -MAX_CAMERA_STEP_PX,
        Math.min(
          MAX_CAMERA_STEP_PX,
          (e.clientY - cameraLastRef.current.y) * settings.cameraSensitivity * 1.5
        )
      );
      cameraLastRef.current = { x: e.clientX, y: e.clientY };

      const accX = cameraFracRef.current.x + rawDx;
      const accY = cameraFracRef.current.y + rawDy;
      const sendX = Math.trunc(accX);
      const sendY = Math.trunc(accY);
      cameraFracRef.current = { x: accX - sendX, y: accY - sendY };
      if (sendX !== 0 || sendY !== 0) {
        session.sendMouseMoveRel(sendX, sendY);
      }
    }
  };

  const handleZonePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (editDragRef.current?.pointerId === e.pointerId) {
      editDragRef.current = null;
      return;
    }
    if (menuPointerIdRef.current === e.pointerId) {
      menuPointerIdRef.current = null;
      const elapsed = performance.now() - menuDownAtRef.current;
      const remaining = Math.max(0, 55 - elapsed);
      // Release left mouse WITHOUT coordinates so closing a menu never injects a post-lock absolute jump!
      if (remaining <= 4) {
        session.sendMouseButton("left", false);
      } else {
        menuReleaseTimerRef.current = window.setTimeout(() => {
          menuReleaseTimerRef.current = null;
          session.sendMouseButton("left", false);
        }, remaining);
      }
      return;
    }
    if (stickPointerIdRef.current === e.pointerId) {
      stickPointerIdRef.current = null;
      for (const k of heldStickKeysRef.current) {
        session.sendKey(k, false);
      }
      heldStickKeysRef.current.clear();
      if (settings.joystickOutputMode === "analog_x360" && hostHasVigem) {
        session.sendGamepadState(
          { padIndex: 0, buttons: 0, lt: 0, rt: 0, lx: 0, ly: 0, rx: 0, ry: 0 },
          true
        );
      }
      setStickUi((s) => ({ ...s, active: false, dx: 0, dy: 0, activeKeys: [] }));
      return;
    }
    if (cameraPointerIdRef.current === e.pointerId) {
      cameraPointerIdRef.current = null;
      cameraPastDeadzoneRef.current = false;
    }
  };

  const handleControlPointerDown = (
    ctrl: VirtualGameControl,
    e: React.PointerEvent<HTMLDivElement>
  ) => {
    if (showSettingsModal || isMenuTapMode) return;
    e.preventDefault();
    e.stopPropagation();

    if (editMode) {
      setSelectedControlId(ctrl.id);
      editDragRef.current = { pointerId: e.pointerId, controlId: ctrl.id };
      try {
        overlayRef.current?.setPointerCapture(e.pointerId);
      } catch {
        // Ignore capture failure on touch
      }
      return;
    }

    if (ctrl.action.kind === "joystick") {
      if (stickPointerIdRef.current !== null) return;
      const b = e.currentTarget.getBoundingClientRect();
      stickPointerIdRef.current = e.pointerId;
      stickOriginRef.current = {
        x: b.left + b.width / 2,
        y: b.top + b.height / 2,
        radius: Math.max(44, ctrl.sizePx * 0.45),
      };
      try {
        e.currentTarget.setPointerCapture(e.pointerId);
      } catch {
        // Ignore
      }
      updateStickVector(e.clientX, e.clientY);
      return;
    }

    // Cancel any pending delayed release for rapid combo taps (e.g. spam left-click/E/Q/F)
    // and cleanly send UP -> DOWN so every single tap registers on 30fps/60fps game engines!
    const aKey = actionKey(ctrl.action);
    const pendingRel = pendingReleaseTimersRef.current.get(aKey);
    if (pendingRel) {
      window.clearTimeout(pendingRel.timer);
      pendingReleaseTimersRef.current.delete(aKey);
      sendVirtualAction(pendingRel.action, false);
    }

    buttonPointersRef.current.set(e.pointerId, {
      controlId: ctrl.id,
      action: ctrl.action,
      downAt: performance.now(),
    });
    setPressedIds((p) => ({ ...p, [ctrl.id]: true }));
    sendVirtualAction(ctrl.action, true);

    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      // Never allow Android WebView InvalidStateError to block key/mouse injection!
    }
  };

  const handleControlPointerMove = (
    ctrl: VirtualGameControl,
    e: React.PointerEvent<HTMLDivElement>
  ) => {
    if (ctrl.action.kind === "joystick" && stickPointerIdRef.current === e.pointerId) {
      e.preventDefault();
      e.stopPropagation();
      updateStickVector(e.clientX, e.clientY);
    }
  };

  const handleControlPointerUp = (
    ctrl: VirtualGameControl,
    e: React.PointerEvent<HTMLDivElement>
  ) => {
    if (ctrl.action.kind === "joystick") {
      handleZonePointerUp(e);
      return;
    }
    const entry = buttonPointersRef.current.get(e.pointerId);
    if (!entry) return;
    buttonPointersRef.current.delete(e.pointerId);

    const aKey = actionKey(entry.action);
    const elapsed = performance.now() - entry.downAt;
    const remaining = Math.max(0, MIN_VIRTUAL_HOLD_MS - elapsed);

    const finishRelease = () => {
      pendingReleaseTimersRef.current.delete(aKey);
      const stillHeld = Array.from(buttonPointersRef.current.values()).some(
        (other) => actionKey(other.action) === aKey
      );
      if (!stillHeld) {
        sendVirtualAction(entry.action, false);
        setPressedIds((p) => {
          const next = { ...p };
          delete next[entry.controlId];
          return next;
        });
      }
    };

    if (remaining <= 4) {
      finishRelease();
    } else {
      const prev = pendingReleaseTimersRef.current.get(aKey);
      if (prev) window.clearTimeout(prev.timer);
      const timer = window.setTimeout(finishRelease, remaining);
      pendingReleaseTimersRef.current.set(aKey, { timer, action: entry.action });
    }
  };

  const handleAddQuickButtonToDraft = (item: {
    label: string;
    action: VirtualControlAction;
  }) => {
    const shortLbl = item.label.split(" ")[0];
    const newCtrl: VirtualGameControl = {
      id: `custom_${Date.now().toString(36)}`,
      label: shortLbl,
      xPct: 50,
      yPct: 48,
      sizePx: 54,
      action: item.action,
      accent: "primary",
    };
    setDraftSettings((prev) => {
      const list = getActiveControls(prev);
      return {
        ...prev,
        customLayouts: {
          ...prev.customLayouts,
          [prev.presetId]: [...list, newCtrl],
        },
      };
    });
    setSelectedControlId(newCtrl.id);
    onNotify(`已添加「${item.label}」到草稿，保存后生效`);
  };

  const handleDeleteControlFromDraft = (controlId: string) => {
    const list = getActiveControls(draftSettings);
    const target = list.find((c) => c.id === controlId);
    if (!target || target.action.kind === "joystick") {
      onNotify("摇杆不可删除");
      return;
    }
    setDraftSettings((prev) => {
      const nextList = getActiveControls(prev).filter((c) => c.id !== controlId);
      return {
        ...prev,
        customLayouts: {
          ...prev.customLayouts,
          [prev.presetId]: nextList,
        },
      };
    });
    if (selectedControlId === controlId) {
      setSelectedControlId(null);
    }
  };

  const handleResetDraftPreset = () => {
    setDraftSettings((prev) => {
      const nextLayouts = { ...prev.customLayouts };
      delete nextLayouts[prev.presetId];
      return { ...prev, customLayouts: nextLayouts };
    });
    setSelectedControlId(null);
    onNotify("已重置当前预设默认键位（点击「保存生效」后应用）");
  };

  const effectiveGamepadLabel =
    settings.gamepadOutputMode === "kbm"
      ? "键鼠映射"
      : settings.gamepadOutputMode === "x360"
        ? "原生 Xbox 360"
        : hostHasVigem
          ? "自动(Xbox 360)"
          : "自动(键鼠映射)";

  const selectedCtrl = selectedControlId
    ? controls.find((c) => c.id === selectedControlId) || null
    : null;

  return (
    <div
      ref={overlayRef}
      className={`game-overlay ${editMode ? "editing" : ""} ${
        showSettingsModal ? "modal-open" : ""
      } ${isMenuTapMode ? "menu-tap-mode" : ""}`}
      onPointerDown={handleZonePointerDown}
      onPointerMove={handleZonePointerMove}
      onPointerUp={handleZonePointerUp}
      onPointerCancel={handleZonePointerUp}
    >
      {/* Bottom-center Game Mode strip: ONLY visible in normal play (hidden during settings/edit so NOTHING overlaps!) */}
      {!editMode && !showSettingsModal && (
        <div
          className="game-mini-bar"
          onPointerDown={(e) => e.stopPropagation()}
          onTouchStart={(e) => e.stopPropagation()}
        >
          {connectedGamepads.length > 0 && !isMenuTapMode && (
            <span className="game-pad-pill" title={connectedGamepads[0].name}>
              🎮 {effectiveGamepadLabel}
            </span>
          )}

          {autoMenuActive && !manualMenuMode ? (
            <button
              type="button"
              className="game-menu-pill"
              title="已检测到游戏显示光标，自动切为菜单直点（点击可临时切回 3D 视角）"
              onClick={() => {
                setSuppressAutoMenu(true);
                cameraGuardUntilRef.current =
                  performance.now() + CAMERA_TRANSITION_GUARD_MS;
                onNotify("🎯 已临时切回 3D 视角控制");
              }}
            >
              🖱️ 菜单直点中
            </button>
          ) : (
            <button
              type="button"
              className={`game-mini-btn ${manualMenuMode ? "active" : ""}`}
              onClick={() => {
                setManualMenuMode((prev) => {
                  const next = !prev;
                  if (next) {
                    onNotify(
                      settings.menuModeHoldAlt
                        ? "🖱️ 菜单直点已开启（已自动按住 Alt 呼出鼠标），直接点击游戏菜单不甩视角"
                        : "🖱️ 菜单直点已开启：直接点击游戏内菜单，不会触发视角旋转"
                    );
                  } else {
                    cameraGuardUntilRef.current =
                      performance.now() + CAMERA_TRANSITION_GUARD_MS;
                    onNotify("🎯 已切回 3D 视角与摇杆控制");
                  }
                  return next;
                });
              }}
            >
              {manualMenuMode ? "🎯 回视角" : "🖱️ 菜单"}
            </button>
          )}

          {isMenuTapMode && (
            <button
              type="button"
              className="game-mini-btn"
              onClick={sendQuickEscTap}
              title="发送 Esc 关闭游戏内菜单"
            >
              Esc
            </button>
          )}

          <button
            type="button"
            className="game-mini-btn"
            onClick={openSettingsModal}
          >
            ⚙ 设置
          </button>
          <button
            type="button"
            className="game-mini-btn danger"
            onClick={() => {
              releaseAllVirtualInputs();
              onExitGameMode();
            }}
          >
            退出
          </button>
        </div>
      )}

      {/* Dedicated single bottom bar during visual drag-edit mode (zero overlap, clear Back / Save actions!) */}
      {editMode && (
        <div
          className="game-edit-banner"
          onPointerDown={(e) => e.stopPropagation()}
          onTouchStart={(e) => e.stopPropagation()}
        >
          <span className="game-edit-hint">拖动按键调位置</span>
          {selectedCtrl && selectedCtrl.action.kind !== "joystick" && (
            <button
              type="button"
              className="game-mini-btn danger"
              onClick={() => handleDeleteControlFromDraft(selectedCtrl.id)}
            >
              删「{selectedCtrl.label}」
            </button>
          )}
          <button
            type="button"
            className="game-mini-btn"
            onClick={handleResetDraftPreset}
          >
            重置
          </button>
          <button
            type="button"
            className="game-mini-btn"
            onClick={returnToSettingsFromEdit}
          >
            返回设置
          </button>
          <button
            type="button"
            className="game-mini-btn save"
            onClick={commitDraftAndSave}
          >
            ✓ 保存生效
          </button>
        </div>
      )}

      {/* Virtual Controls Layer */}
      {controls.map((ctrl) => {
        if (ctrl.action.kind === "joystick") {
          const isFloating =
            !editMode && activeSettings.dynamicJoystick && stickUi.active;
          const style: React.CSSProperties = isFloating
            ? {
                left: `${stickUi.originX}px`,
                top: `${stickUi.originY}px`,
                width: `${ctrl.sizePx}px`,
                height: `${ctrl.sizePx}px`,
                opacity: Math.min(0.95, activeSettings.opacity + 0.18),
              }
            : {
                left: `${ctrl.xPct}%`,
                top: `${ctrl.yPct}%`,
                width: `${ctrl.sizePx}px`,
                height: `${ctrl.sizePx}px`,
                opacity: activeSettings.opacity,
              };
          return (
            <div
              key={ctrl.id}
              className={`game-joystick ${stickUi.active ? "active" : ""} ${
                editMode && selectedControlId === ctrl.id ? "selected" : ""
              }`}
              style={style}
              onPointerDown={(e) => handleControlPointerDown(ctrl, e)}
              onPointerMove={(e) => handleControlPointerMove(ctrl, e)}
              onPointerUp={(e) => handleControlPointerUp(ctrl, e)}
              onPointerCancel={(e) => handleControlPointerUp(ctrl, e)}
            >
              <span className="joy-dir joy-w">W</span>
              <span className="joy-dir joy-s">S</span>
              <span className="joy-dir joy-a">A</span>
              <span className="joy-dir joy-d">D</span>
              <div
                className="game-joystick-knob"
                style={{
                  transform: `translate(${stickUi.dx}px, ${stickUi.dy}px)`,
                }}
              >
                {stickUi.activeKeys.length > 0
                  ? stickUi.activeKeys.join("+")
                  : activeSettings.joystickOutputMode === "analog_x360" &&
                      hostHasVigem
                    ? "LS"
                    : "WASD"}
              </div>
            </div>
          );
        }

        const isPressed = Boolean(pressedIds[ctrl.id]);
        return (
          <div
            key={ctrl.id}
            className={`game-btn ${ctrl.accent || "neutral"} ${
              isPressed ? "pressed" : ""
            } ${editMode && selectedControlId === ctrl.id ? "selected" : ""}`}
            style={{
              left: `${ctrl.xPct}%`,
              top: `${ctrl.yPct}%`,
              width: `${ctrl.sizePx}px`,
              height: `${ctrl.sizePx}px`,
              opacity: isPressed ? 0.96 : activeSettings.opacity,
            }}
            onPointerDown={(e) => handleControlPointerDown(ctrl, e)}
            onPointerUp={(e) => handleControlPointerUp(ctrl, e)}
            onPointerCancel={(e) => handleControlPointerUp(ctrl, e)}
            onLostPointerCapture={(e) => handleControlPointerUp(ctrl, e)}
          >
            <strong>{ctrl.label}</strong>
            {ctrl.subLabel && <span>{ctrl.subLabel}</span>}
          </div>
        );
      })}

      {/* Centered Game Mode Settings & Key Remap Modal (with explicit Save / Cancel footer!) */}
      {showSettingsModal && (
        <div
          className="game-settings-backdrop"
          onPointerDown={(e) => e.stopPropagation()}
          onTouchStart={(e) => e.stopPropagation()}
        >
          <div className="game-config-modal">
            <div className="game-drawer-head">
              <strong>🎮 游戏模式 & 键位设置</strong>
              <button
                type="button"
                className="tb-btn"
                onClick={cancelDraftAndClose}
              >
                ✕
              </button>
            </div>

            <div className="game-modal-scroll">
              <div className="game-drawer-section">
                <div className="game-drawer-label">键位预设（参考 UU 远程常用方案）</div>
                <div className="game-preset-grid">
                  {PRESET_ORDER.map((id) => {
                    const preset = BUILTIN_GAME_PRESETS[id];
                    return (
                      <button
                        key={id}
                        type="button"
                        className={`tb-btn ${
                          draftSettings.presetId === id ? "active" : ""
                        }`}
                        onClick={() =>
                          setDraftSettings((prev) => ({ ...prev, presetId: id }))
                        }
                      >
                        {preset.name}
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Key Remapping Section inside Settings */}
              <div className="game-drawer-section game-remap-box">
                <div className="game-remap-head">
                  <div className="game-drawer-label">自定义键位布局（改键）</div>
                  <button
                    type="button"
                    className="tb-btn connect-chip"
                    onClick={enterDragEditFromSettings}
                  >
                    🎯 拖动调整按键位置
                  </button>
                </div>

                <div className="game-active-keys-list">
                  {getActiveControls(draftSettings).map((c) => (
                    <span key={c.id} className="game-key-chip">
                      <span>{c.label}</span>
                      {c.action.kind !== "joystick" && (
                        <button
                          type="button"
                          className="game-key-chip-del"
                          aria-label={`删除 ${c.label}`}
                          onClick={() => handleDeleteControlFromDraft(c.id)}
                        >
                          ×
                        </button>
                      )}
                    </span>
                  ))}
                </div>

                <div className="game-drawer-label">添加自定义按键</div>
                <div className="game-quick-add-grid">
                  {QUICK_ADD_KEYS.map((item) => (
                    <button
                      key={item.label}
                      type="button"
                      className="tb-btn"
                      onClick={() => handleAddQuickButtonToDraft(item)}
                    >
                      + {item.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="game-drawer-section">
                <div className="game-drawer-label">
                  物理手柄适配（
                  {connectedGamepads.length > 0
                    ? `已识别：${connectedGamepads[0].name}`
                    : "连接蓝牙/OTG 手柄即自动识别"}
                  ）
                </div>
                <div className="tb-segmented flex-1">
                  {(
                    [
                      { id: "auto", label: "自动" },
                      { id: "x360", label: "Xbox 360透传" },
                      { id: "kbm", label: "键鼠映射" },
                    ] as const
                  ).map((m) => (
                    <button
                      key={m.id}
                      type="button"
                      className={`tb-seg-btn ${
                        draftSettings.gamepadOutputMode === m.id ? "active" : ""
                      }`}
                      onClick={() =>
                        setDraftSettings((prev) => ({
                          ...prev,
                          gamepadOutputMode: m.id,
                        }))
                      }
                    >
                      {m.label}
                    </button>
                  ))}
                </div>
                <div className="game-drawer-hint">
                  {hostHasVigem
                    ? "✅ 被控电脑已检测到 ViGEmBus 驱动：支持真 360° 模拟摇杆、线性扳机与游戏震动回传。"
                    : "ℹ️ 被控电脑未检测到 ViGEmBus 驱动：已自动使用免驱动「键鼠映射」（左摇杆 WASD + 右摇杆视角 + RT/LT 左右键），安装 ViGEmBus 后即解锁原生 Xbox 360 手柄。"}
                </div>
              </div>

              <div className="game-drawer-section">
                <div className="game-slider-row">
                  <span>按键透明度 ({Math.round(draftSettings.opacity * 100)}%)</span>
                  <input
                    type="range"
                    min={0.25}
                    max={0.95}
                    step={0.05}
                    value={draftSettings.opacity}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        opacity: Number(e.target.value),
                      }))
                    }
                  />
                </div>
                <div className="game-slider-row">
                  <span>
                    滑屏视角灵敏度 ({draftSettings.cameraSensitivity.toFixed(1)}x)
                  </span>
                  <input
                    type="range"
                    min={0.4}
                    max={3.0}
                    step={0.1}
                    value={draftSettings.cameraSensitivity}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        cameraSensitivity: Number(e.target.value),
                      }))
                    }
                  />
                </div>
                <div className="game-slider-row">
                  <span>视角起手防抖死区 ({draftSettings.cameraDeadzonePx}px)</span>
                  <input
                    type="range"
                    min={0}
                    max={16}
                    step={1}
                    value={draftSettings.cameraDeadzonePx}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        cameraDeadzonePx: Number(e.target.value),
                      }))
                    }
                  />
                </div>
                <div className="game-slider-row">
                  <span>手柄视角速度 ({draftSettings.gamepadLookSensitivity})</span>
                  <input
                    type="range"
                    min={4}
                    max={30}
                    step={1}
                    value={draftSettings.gamepadLookSensitivity}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        gamepadLookSensitivity: Number(e.target.value),
                      }))
                    }
                  />
                </div>
              </div>

              <div className="game-drawer-toggles">
                <label>
                  <input
                    type="checkbox"
                    checked={draftSettings.autoMenuCursorMode}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        autoMenuCursorMode: e.target.checked,
                      }))
                    }
                  />
                  主机显示光标时自动切「菜单直点」（打开背包/地图不甩视角）
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={draftSettings.menuModeHoldAlt}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        menuModeHoldAlt: e.target.checked,
                      }))
                    }
                  />
                  点底部「🖱️ 菜单」时自动按住 Alt 呼出鼠标（适配原神/鸣潮）
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={draftSettings.dynamicJoystick}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        dynamicJoystick: e.target.checked,
                      }))
                    }
                  />
                  左区动态浮现摇杆（跟手落点）
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={draftSettings.autoSprintOuterRing}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        autoSprintOuterRing: e.target.checked,
                      }))
                    }
                  />
                  摇杆前推到底自动按 Shift 冲刺
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={draftSettings.gamepadRumbleEnabled}
                    onChange={(e) =>
                      setDraftSettings((prev) => ({
                        ...prev,
                        gamepadRumbleEnabled: e.target.checked,
                      }))
                    }
                  />
                  游戏手柄震动反馈回传
                </label>
                {hostHasVigem && (
                  <label>
                    <input
                      type="checkbox"
                      checked={draftSettings.joystickOutputMode === "analog_x360"}
                      onChange={(e) =>
                        setDraftSettings((prev) => ({
                          ...prev,
                          joystickOutputMode: e.target.checked
                            ? "analog_x360"
                            : "wasd",
                        }))
                      }
                    />
                    虚拟摇杆输出 360° 原生 Xbox 左摇杆（关闭则输出 WASD）
                  </label>
                )}
              </div>
            </div>

            <div className="game-modal-footer">
              <button
                type="button"
                className="tb-btn"
                onClick={handleResetDraftPreset}
              >
                恢复默认
              </button>
              <div className="game-modal-footer-right">
                <button
                  type="button"
                  className="tb-btn"
                  onClick={cancelDraftAndClose}
                >
                  取消
                </button>
                <button
                  type="button"
                  className="tb-btn game-save-primary"
                  onClick={commitDraftAndSave}
                >
                  ✓ 保存生效
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
