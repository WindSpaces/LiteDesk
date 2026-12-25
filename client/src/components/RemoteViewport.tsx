import React, { useCallback, useEffect, useRef, useState } from "react";
import type { MouseButton } from "../types/protocol";
import type { RemoteSessionController } from "../lib/webrtcSession";
import type { TouchInputMode } from "./FloatingToolbar";

interface Props {
  stream: MediaStream | null;
  session: RemoteSessionController;
  isDesktop: boolean;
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
}) => {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const pressedButtonsRef = useRef<Set<MouseButton>>(new Set());

  const [pan, setPan] = useState({ x: 0, y: 0 });
  const scaleRef = useRef(zoomScale);
  const panRef = useRef(pan);
  scaleRef.current = zoomScale;
  panRef.current = pan;

  const mouseAllowed = !isViewOnly && !inputPaused && canControlMouse;
  const keyboardAllowed = !isViewOnly && !inputPaused && canControlKeyboard;
  const autoClipboardActive = isDesktop && clipboardEnabled && canClipboard;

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
      e.preventDefault();
      if (
        !e.repeat &&
        autoClipboardActive &&
        (e.ctrlKey || e.metaKey) &&
        e.code === "KeyV"
      ) {
        syncLocalClipboardIfOptedIn();
      }
      if (!e.repeat) {
        session.sendKey(e.code, true);
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (isTypingInput(e.target)) return;
      if (!keyboardAllowed) return;
      e.preventDefault();
      session.sendKey(e.code, false);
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
    const btn = JS_BUTTON_MAP[e.button];
    if (!btn) return;
    pressedButtonsRef.current.add(btn);
    const { xNorm, yNorm } = toNormalizedCoords(e.clientX, e.clientY);
    session.sendMouseButton(btn, true, xNorm, yNorm);
  };

  const handleMouseUp = (e: React.MouseEvent) => {
    if (!mouseAllowed) return;
    e.preventDefault();
    const btn = JS_BUTTON_MAP[e.button];
    if (!btn) return;
    pressedButtonsRef.current.delete(btn);
    const { xNorm, yNorm } = toNormalizedCoords(e.clientX, e.clientY);
    session.sendMouseButton(btn, false, xNorm, yNorm);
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
          window.setTimeout(() => session.sendMouseButton("left", false), 30);
          ts.lastTapTime = Date.now();
        } else if (ts.hadMultiTouch && ts.count === 2) {
          session.sendMouseButton("right", true);
          window.setTimeout(() => session.sendMouseButton("right", false), 30);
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
        className={`video-stage ${!mouseAllowed ? "view-only-cursor" : ""}`}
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
