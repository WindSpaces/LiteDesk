import React, { useCallback, useEffect, useRef, useState } from "react";
import type { MouseButton } from "../types/protocol";
import type { RemoteSessionController } from "../lib/webrtcSession";
import {
  listenNativeCaptureReleased,
  listenNativeSystemKey,
  setPcInputCapture,
} from "../lib/desktopCapture";
import type { TouchInputMode } from "./FloatingToolbar";

interface Props {
  stream: MediaStream | null;
  session: RemoteSessionController;
  isDesktop: boolean;
  gameModeEnabled: boolean;
  clipboardEnabled: boolean;
  canClipboard: boolean;
  canControlMouse: boolean;
  canControlKeyboard: boolean;
  inputPaused: boolean;
  isViewOnly: boolean;
  touchMode: TouchInputMode;
  zoomScale: number;
  panMode: boolean;
  audioEnabled: boolean;
  onZoomScaleChange: (scale: number) => void;
  onPanModeChange: (panMode: boolean) => void;
  onToggleFullscreen?: () => void;
  onExitGameMode?: () => void;
  onNotify?: (msg: string) => void;
}

const MIN_SCALE = 1.0;
const MAX_SCALE = 3.5;

const JS_BUTTON_MAP: Record<number, MouseButton> = {
  0: "left",
  1: "middle",
  2: "right",
  3: "back",
  4: "forward",
};

function isWinKeyCode(code: string): boolean {
  return (
    code === "MetaLeft" ||
    code === "MetaRight" ||
    code === "OSLeft" ||
    code === "OSRight"
  );
}

/**
 * Computes exact rendered video rect inside an `object-fit: contain` <video> element
 * so mouse clicks and direct touches map accurately even when CSS-zoomed & panned.
 */
function getVideoContentRect(video: HTMLVideoElement): DOMRect {
  const box = video.getBoundingClientRect();
  const vw = video.videoWidth || 1920;
  const vh = video.videoHeight || 1080;
  const boxRatio = box.width / Math.max(1, box.height);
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

export const RemoteViewport: React.FC<Props> = React.memo(({
  stream,
  session,
  isDesktop,
  gameModeEnabled,
  clipboardEnabled,
  canClipboard,
  canControlMouse,
  canControlKeyboard,
  inputPaused,
  isViewOnly,
  touchMode,
  zoomScale,
  panMode,
  audioEnabled,
  onZoomScaleChange,
  onPanModeChange,
  onToggleFullscreen,
  onExitGameMode,
  onNotify,
}) => {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const pressedButtonsRef = useRef<Set<MouseButton>>(new Set());
  const nativeWinHookActiveRef = useRef(false);
  const pointerLockedRef = useRef(false);
  const [pointerLocked, setPointerLocked] = useState(false);
  const [cursorClipSuspended, setCursorClipSuspended] = useState(false);

  const [pan, setPan] = useState({ x: 0, y: 0 });
  const scaleRef = useRef(zoomScale);
  const panRef = useRef(pan);
  scaleRef.current = zoomScale;
  panRef.current = pan;

  const mouseAllowed = !isViewOnly && !inputPaused && canControlMouse;
  const keyboardAllowed = !isViewOnly && !inputPaused && canControlKeyboard;
  const autoClipboardActive = isDesktop && clipboardEnabled && canClipboard;
  const pcGameLockWanted = isDesktop && gameModeEnabled && mouseAllowed;

  const requestStagePointerLock = useCallback(() => {
    const el = stageRef.current;
    if (!el || document.pointerLockElement === el) return;
    try {
      // Blur any focused toolbar button so Space/Enter never re-triggers UI chrome
      (document.activeElement as HTMLElement | null)?.blur?.();
      el.focus?.({ preventScroll: true });
      const maybePromise = (
        el as HTMLDivElement & {
          requestPointerLock?: (opts?: { unadjustedMovement?: boolean }) => Promise<void> | void;
        }
      ).requestPointerLock?.({ unadjustedMovement: true });
      if (maybePromise && typeof maybePromise.catch === "function") {
        maybePromise.catch(() => {
          try {
            el.requestPointerLock?.();
          } catch {
            // Ignore when browser requires direct click gesture
          }
        });
      }
    } catch {
      try {
        el.requestPointerLock?.();
      } catch {
        // Ignore
      }
    }
  }, []);

  const exitStagePointerLock = useCallback(() => {
    if (document.pointerLockElement) {
      try {
        document.exitPointerLock?.();
      } catch {
        // Ignore
      }
    }
  }, []);

  // Track browser Pointer Lock state for PC 360° relative mouse control.
  useEffect(() => {
    const onPlChange = () => {
      const locked =
        Boolean(stageRef.current) &&
        document.pointerLockElement === stageRef.current;
      pointerLockedRef.current = locked;
      setPointerLocked(locked);
      if (locked) {
        setCursorClipSuspended(false);
        if (isDesktop && gameModeEnabled) {
          void setPcInputCapture(keyboardAllowed, true);
        }
      }
    };
    document.addEventListener("pointerlockchange", onPlChange);
    return () => {
      document.removeEventListener("pointerlockchange", onPlChange);
      exitStagePointerLock();
    };
  }, [isDesktop, gameModeEnabled, keyboardAllowed, exitStagePointerLock]);

  // Sync Windows native input capture (WH_KEYBOARD_LL for Win key + ClipCursor anti-escape lock).
  useEffect(() => {
    if (!isDesktop) return;
    let disposed = false;
    const wantSysKeys = keyboardAllowed;
    const wantCursorLock = pcGameLockWanted && !cursorClipSuspended;

    void setPcInputCapture(wantSysKeys, wantCursorLock).then((ok) => {
      if (!disposed) {
        nativeWinHookActiveRef.current = ok && wantSysKeys;
      }
    });

    if (pcGameLockWanted && !cursorClipSuspended) {
      requestStagePointerLock();
    } else {
      exitStagePointerLock();
    }

    return () => {
      disposed = true;
    };
  }, [
    isDesktop,
    keyboardAllowed,
    pcGameLockWanted,
    cursorClipSuspended,
    requestStagePointerLock,
    exitStagePointerLock,
  ]);

  // Reset clip suspension when toggling PC game mode on/off.
  useEffect(() => {
    if (!gameModeEnabled) {
      setCursorClipSuspended(false);
      exitStagePointerLock();
    } else if (isDesktop) {
      setCursorClipSuspended(false);
    }
  }, [gameModeEnabled, isDesktop, exitStagePointerLock]);

  // Subscribe to native Windows Win-key intercepts & Ctrl+Alt cursor-release events; clean up on unmount!
  useEffect(() => {
    if (!isDesktop) return;
    let unlistenKey: (() => void) | null = null;
    let unlistenRel: (() => void) | null = null;

    void listenNativeSystemKey((ev) => {
      const target = document.activeElement;
      if (
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement
      ) {
        return;
      }
      if (!keyboardAllowed) return;
      session.sendKey(ev.code, ev.pressed);
    }).then((fn) => {
      unlistenKey = fn;
    });

    void listenNativeCaptureReleased((ev) => {
      setCursorClipSuspended(true);
      exitStagePointerLock();
      session.releaseAllKeys();
      if (ev.reason === "ctrl_alt") {
        onNotify?.("已通过 Ctrl+Alt 释放本机鼠标（点击画面可重新锁定视角）");
      }
    }).then((fn) => {
      unlistenRel = fn;
    });

    return () => {
      nativeWinHookActiveRef.current = false;
      unlistenKey?.();
      unlistenRel?.();
      exitStagePointerLock();
      void setPcInputCapture(false, false);
    };
  }, [isDesktop, keyboardAllowed, session, exitStagePointerLock, onNotify]);

  const clampPan = useCallback((x: number, y: number, s: number) => {
    const stage = stageRef.current;
    if (!stage || s <= 1.01) {
      return { x: 0, y: 0 };
    }
    const maxX = Math.max(0, ((s - 1) * stage.clientWidth) / 2);
    const maxY = Math.max(0, ((s - 1) * stage.clientHeight) / 2);
    return {
      x: Math.max(-maxX, Math.min(maxX, x)),
      y: Math.max(-maxY, Math.min(maxY, y)),
    };
  }, []);

  useEffect(() => {
    if (zoomScale <= 1.01) {
      setPan({ x: 0, y: 0 });
      if (panMode) {
        onPanModeChange(false);
      }
    } else {
      setPan((prev) => clampPan(prev.x, prev.y, zoomScale));
    }
  }, [zoomScale, clampPan, panMode, onPanModeChange]);

  useEffect(() => {
    const v = videoRef.current;
    if (!v || !stream) return;
    v.srcObject = stream;
    v.muted = !audioEnabled;
    void v.play().catch(() => {});
  }, [stream]);

  useEffect(() => {
    if (videoRef.current) {
      videoRef.current.muted = !audioEnabled;
    }
  }, [audioEnabled]);

  // Global keyboard forwarding & opt-in PC clipboard auto-sync (PRIV-01: zero auto read when OFF).
  useEffect(() => {
    const isTypingInput = (target: EventTarget | null) =>
      target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement;

    const syncLocalClipboardIfOptedIn = () => {
      if (!autoClipboardActive) return;
      navigator.clipboard
        ?.readText()
        .then((text) => {
          if (text) {
            session.sendClipboardAuto(text);
          }
        })
        .catch(() => {});
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (isTypingInput(e.target)) return;
      if (isDesktop && e.ctrlKey && e.altKey && e.code === "Enter") {
        e.preventDefault();
        session.releaseAllKeys();
        onToggleFullscreen?.();
        return;
      }
      if (!keyboardAllowed) return;
      // Avoid duplicate Win key when native Windows WH_KEYBOARD_LL already forwarded it exclusively.
      if (nativeWinHookActiveRef.current && isWinKeyCode(e.code)) {
        e.preventDefault();
        return;
      }
      e.preventDefault();
      if (
        !e.repeat &&
        autoClipboardActive &&
        (e.ctrlKey || e.metaKey) &&
        e.code === "KeyV"
      ) {
        syncLocalClipboardIfOptedIn();
      }
      if (!e.repeat && e.code) {
        session.sendKey(e.code, true);
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (isTypingInput(e.target)) return;
      if (!keyboardAllowed) return;
      if (nativeWinHookActiveRef.current && isWinKeyCode(e.code)) {
        e.preventDefault();
        return;
      }
      e.preventDefault();
      if (e.code) {
        session.sendKey(e.code, false);
      }
    };

    const onBlur = () => {
      session.releaseAllKeys();
      pressedButtonsRef.current.forEach((btn) => {
        session.sendMouseButton(btn, false);
      });
      pressedButtonsRef.current.clear();
    };

    const onFocus = () => {
      syncLocalClipboardIfOptedIn();
    };

    const onWindowMouseUp = (e: MouseEvent) => {
      const btn = JS_BUTTON_MAP[e.button];
      if (btn && pressedButtonsRef.current.has(btn)) {
        pressedButtonsRef.current.delete(btn);
        session.sendMouseButton(btn, false);
      }
    };

    const onPaste = (e: ClipboardEvent) => {
      if (isTypingInput(e.target)) return;
      if (!autoClipboardActive) return;
      const text = e.clipboardData?.getData("text/plain");
      if (text) {
        session.sendClipboardAuto(text);
      }
    };

    if (autoClipboardActive) {
      syncLocalClipboardIfOptedIn();
    }
    window.addEventListener("keydown", onKeyDown, { capture: true });
    window.addEventListener("keyup", onKeyUp, { capture: true });
    window.addEventListener("blur", onBlur);
    window.addEventListener("focus", onFocus);
    window.addEventListener("mouseup", onWindowMouseUp);
    window.addEventListener("paste", onPaste);

    return () => {
      window.removeEventListener("keydown", onKeyDown, { capture: true });
      window.removeEventListener("keyup", onKeyUp, { capture: true });
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("mouseup", onWindowMouseUp);
      window.removeEventListener("paste", onPaste);
    };
  }, [
    session,
    isDesktop,
    autoClipboardActive,
    keyboardAllowed,
    onToggleFullscreen,
  ]);

  const toNormalizedCoords = (clientX: number, clientY: number) => {
    const v = videoRef.current;
    if (!v) return { xNorm: 32768, yNorm: 32768 };
    const rect = getVideoContentRect(v);
    const nx = (clientX - rect.left) / Math.max(1, rect.width);
    const ny = (clientY - rect.top) / Math.max(1, rect.height);
    return {
      xNorm: Math.max(0, Math.min(65535, Math.round(nx * 65535))),
      yNorm: Math.max(0, Math.min(65535, Math.round(ny * 65535))),
    };
  };

  const lastMoveSentRef = useRef<number>(0);

  const handleMouseMove = (e: React.MouseEvent) => {
    if (!mouseAllowed) return;
    // In PC Pointer Lock (Game Mode), send raw infinite relative mouse deltas (never hits screen edge!)
    if (isDesktop && pointerLockedRef.current) {
      const dx = e.movementX;
      const dy = e.movementY;
      if (dx !== 0 || dy !== 0) {
        session.sendMouseMoveRel(dx, dy);
      }
      return;
    }

    const now = performance.now();
    if (now - lastMoveSentRef.current < 8) {
      return;
    }
    lastMoveSentRef.current = now;
    const { xNorm, yNorm } = toNormalizedCoords(e.clientX, e.clientY);
    session.sendMouseMoveAbs(xNorm, yNorm);
  };

  const handleMouseDown = (e: React.MouseEvent) => {
    if (!mouseAllowed) return;
    e.preventDefault();
    (document.activeElement as HTMLElement | null)?.blur?.();

    // Clicking inside the remote screen while in PC Game Mode engages Pointer Lock + Win32 ClipCursor.
    if (pcGameLockWanted && !pointerLockedRef.current) {
      setCursorClipSuspended(false);
      void setPcInputCapture(keyboardAllowed, true);
      requestStagePointerLock();
    }

    const btn = JS_BUTTON_MAP[e.button];
    if (!btn) return;
    pressedButtonsRef.current.add(btn);
    if (isDesktop && pointerLockedRef.current) {
      // Pure relative click without teleporting cursor in 3D games!
      session.sendMouseButton(btn, true);
    } else {
      const { xNorm, yNorm } = toNormalizedCoords(e.clientX, e.clientY);
      session.sendMouseButton(btn, true, xNorm, yNorm);
    }
  };

  const handleMouseUp = (e: React.MouseEvent) => {
    if (!mouseAllowed) return;
    e.preventDefault();
    const btn = JS_BUTTON_MAP[e.button];
    if (!btn) return;
    pressedButtonsRef.current.delete(btn);
    if (isDesktop && pointerLockedRef.current) {
      session.sendMouseButton(btn, false);
    } else {
      const { xNorm, yNorm } = toNormalizedCoords(e.clientX, e.clientY);
      session.sendMouseButton(btn, false, xNorm, yNorm);
    }
  };

  const handleWheel = (e: React.WheelEvent) => {
    if (!mouseAllowed) return;
    e.preventDefault();
    const dy = -Math.sign(e.deltaY) * Math.min(240, Math.max(40, Math.abs(e.deltaY)));
    const dx = Math.sign(e.deltaX) * Math.min(240, Math.abs(e.deltaX));
    session.sendMouseWheel(dx, dy);
  };

  const touchState = useRef({
    count: 0,
    hadMultiTouch: false,
    startTime: 0,
    lastTapTime: 0,
    draggingLeft: false,
    isPinching: false,
    moved: false,
    lastX: 0,
    lastY: 0,
    lastMidX: 0,
    lastMidY: 0,
    startDist: 0,
    lastDist: 0,
  });

  const isSingleFingerPanActive = zoomScale > 1.01 && (panMode || !mouseAllowed);

  const handleTouchStart = (e: React.TouchEvent) => {
    const ts = touchState.current;
    const now = Date.now();
    ts.count = e.touches.length;
    ts.moved = false;

    if (e.touches.length === 1) {
      const t = e.touches[0];
      ts.hadMultiTouch = false;
      ts.isPinching = false;
      ts.startTime = now;
      ts.lastX = t.clientX;
      ts.lastY = t.clientY;

      if (isSingleFingerPanActive || !mouseAllowed) {
        return;
      }

      if (touchMode === "touchpad" && now - ts.lastTapTime < 260) {
        ts.draggingLeft = true;
        session.sendMouseButton("left", true);
      } else if (touchMode === "direct") {
        const { xNorm, yNorm } = toNormalizedCoords(t.clientX, t.clientY);
        session.sendMouseButton("left", true, xNorm, yNorm);
      }
    } else if (e.touches.length === 2) {
      ts.hadMultiTouch = true;
      ts.isPinching = false;
      if (ts.draggingLeft) {
        ts.draggingLeft = false;
        session.sendMouseButton("left", false);
      } else if (mouseAllowed && touchMode === "direct" && !isSingleFingerPanActive) {
        session.sendMouseButton("left", false);
      }
      ts.startTime = now;
      const t0 = e.touches[0];
      const t1 = e.touches[1];
      ts.lastMidX = (t0.clientX + t1.clientX) / 2;
      ts.lastMidY = (t0.clientY + t1.clientY) / 2;
      const dist = Math.hypot(t1.clientX - t0.clientX, t1.clientY - t0.clientY);
      ts.startDist = dist;
      ts.lastDist = dist;
    }
  };

  const handleTouchMove = (e: React.TouchEvent) => {
    const ts = touchState.current;

    if (e.touches.length === 1) {
      if (ts.hadMultiTouch) return;

      const t = e.touches[0];
      const dx = t.clientX - ts.lastX;
      const dy = t.clientY - ts.lastY;
      ts.lastX = t.clientX;
      ts.lastY = t.clientY;

      if (Math.hypot(dx, dy) > 2) {
        ts.moved = true;
      }

      if (isSingleFingerPanActive) {
        setPan((prev) => clampPan(prev.x + dx, prev.y + dy, scaleRef.current));
        return;
      }

      if (!mouseAllowed) {
        return;
      }

      if (touchMode === "touchpad") {
        const speed = Math.hypot(dx, dy);
        const gain = speed > 14 ? 2.1 : 1.35;
        session.sendMouseMoveRel(dx * gain, dy * gain);
      } else {
        const { xNorm, yNorm } = toNormalizedCoords(t.clientX, t.clientY);
        session.sendMouseMoveAbs(xNorm, yNorm);
      }
    } else if (e.touches.length === 2) {
      const t0 = e.touches[0];
      const t1 = e.touches[1];
      const midX = (t0.clientX + t1.clientX) / 2;
      const midY = (t0.clientY + t1.clientY) / 2;
      const dx = midX - ts.lastMidX;
      const dy = midY - ts.lastMidY;
      ts.lastMidX = midX;
      ts.lastMidY = midY;

      const dist = Math.hypot(t1.clientX - t0.clientX, t1.clientY - t0.clientY);
      const distDeltaFromStart = Math.abs(dist - ts.startDist);
      const prevDist = Math.max(10, ts.lastDist);
      ts.lastDist = dist;

      if (Math.hypot(dx, dy) > 3 || distDeltaFromStart > 8) {
        ts.moved = true;
      }

      if (distDeltaFromStart > 16) {
        ts.isPinching = true;
      }

      const curScale = scaleRef.current;
      if (ts.isPinching || curScale > 1.01) {
        const ratio = dist / prevDist;
        let nextScale = curScale;
        if (ts.isPinching && Number.isFinite(ratio) && ratio > 0.5 && ratio < 2.0) {
          nextScale = Math.max(MIN_SCALE, Math.min(MAX_SCALE, curScale * ratio));
          if (nextScale < 1.04) nextScale = 1.0;
          if (Math.abs(nextScale - curScale) > 0.005) {
            onZoomScaleChange(nextScale);
          }
        }
        setPan((prev) => clampPan(prev.x + dx, prev.y + dy, nextScale));
      } else if (mouseAllowed) {
        session.sendMouseWheel(-dx * 2.5, dy * 3.5);
      }
    }
  };

  const handleTouchEnd = (e: React.TouchEvent) => {
    const ts = touchState.current;
    const elapsed = Date.now() - ts.startTime;

    if (e.touches.length === 0) {
      if (ts.draggingLeft) {
        ts.draggingLeft = false;
        session.sendMouseButton("left", false);
      } else if (
        mouseAllowed &&
        !isSingleFingerPanActive &&
        !ts.hadMultiTouch &&
        touchMode === "direct" &&
        ts.count === 1
      ) {
        session.sendMouseButton("left", false);
      } else if (mouseAllowed && !ts.moved && elapsed < 240) {
        if (
          !ts.hadMultiTouch &&
          !isSingleFingerPanActive &&
          ts.count === 1 &&
          touchMode === "touchpad"
        ) {
          session.sendMouseButton("left", true);
          window.setTimeout(() => session.sendMouseButton("left", false), 55);
          ts.lastTapTime = Date.now();
        } else if (ts.hadMultiTouch && ts.count === 2) {
          session.sendMouseButton("right", true);
          window.setTimeout(() => session.sendMouseButton("right", false), 55);
        }
      }
      ts.count = 0;
      ts.hadMultiTouch = false;
      ts.isPinching = false;
    }
  };

  return (
    <div className="viewport-root">
      <div
        ref={stageRef}
        tabIndex={-1}
        className={`video-stage ${!mouseAllowed ? "view-only-cursor" : ""} ${
          isDesktop && pointerLocked ? "pointer-locked-cursor" : ""
        }`}
        style={{
          transform: `translate3d(${pan.x}px, ${pan.y}px, 0) scale(${zoomScale})`,
          willChange: "transform",
        }}
        onContextMenu={(e) => e.preventDefault()}
        onMouseMove={handleMouseMove}
        onMouseDown={handleMouseDown}
        onMouseUp={handleMouseUp}
        onWheel={handleWheel}
        onTouchStart={handleTouchStart}
        onTouchMove={handleTouchMove}
        onTouchEnd={handleTouchEnd}
      >
        <video
          ref={videoRef}
          className="remote-video"
          autoPlay
          playsInline
          muted={!audioEnabled}
        />
      </div>

      {/* Desktop PC Game Mode subtle status / re-lock pill (hidden while locked so gameplay is 100% unobstructed) */}
      {isDesktop && gameModeEnabled && mouseAllowed && !pointerLocked && (
        <div
          className="pc-game-lock-pill"
          onPointerDown={(e) => e.stopPropagation()}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <span>🎮 PC 游戏模式：点击画面锁定鼠标（360°视角防划出 · 按 Ctrl+Alt 释放 · Win 仅控远端）</span>
          <button
            type="button"
            className="tb-btn connect-chip"
            onClick={() => {
              setCursorClipSuspended(false);
              void setPcInputCapture(keyboardAllowed, true);
              requestStagePointerLock();
            }}
          >
            🔒 立即锁定
          </button>
          {onExitGameMode && (
            <button
              type="button"
              className="tb-btn danger-chip"
              onClick={() => {
                exitStagePointerLock();
                onExitGameMode();
              }}
            >
              退出游戏
            </button>
          )}
        </div>
      )}

      {zoomScale > 1.01 && (
        <div
          className="zoom-controls-pill"
          onPointerDown={(e) => e.stopPropagation()}
          onTouchStart={(e) => e.stopPropagation()}
        >
          {mouseAllowed && (
            <button
              type="button"
              className={`tb-btn ${panMode ? "active" : ""}`}
              onClick={() => onPanModeChange(!panMode)}
            >
              {panMode ? "🖐 拖屏中（单指拖动）" : "🖐 切到单指拖屏"}
            </button>
          )}
          <button
            type="button"
            className="tb-btn"
            onClick={() => {
              onPanModeChange(false);
              onZoomScaleChange(1.0);
              setPan({ x: 0, y: 0 });
            }}
          >
            {zoomScale.toFixed(1)}x 复位
          </button>
        </div>
      )}
    </div>
  );
});
