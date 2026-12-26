import React, { useEffect, useRef, useState } from "react";
import type {
  AndroidNavAction,
  ClientPlatform,
  FpsPreset,
  HudStats,
  QualityPreset,
  SpecialCombo,
  StreamSettings,
} from "../types/protocol";
import { QUALITY_TIER_META } from "../lib/connectionQuality";
import type { PcUpdateState } from "../lib/pcUpdater";
import { FPS_PRESETS, QUALITY_PRESETS } from "../lib/streamQuality";

export type TouchInputMode = "touchpad" | "direct";

interface Props {
  platform: ClientPlatform;
  hostName: string;
  hud: HudStats;
  streamSettings: StreamSettings;
  audioEnabled: boolean;
  clipboardEnabled: boolean;
  touchMode: TouchInputMode;
  zoomScale: number;
  panMode: boolean;
  showKeybar: boolean;
  fullscreen: boolean;
  onChangeQualityPreset: (preset: QualityPreset) => void;
  onChangeTargetFps: (fps: FpsPreset) => void;
  onToggleAutoAdapt: () => void;
  onReconnect: () => void;
  onToggleAudio: () => void;
  onToggleClipboard: () => void;
  onSendLocalClipboard: () => void;
  onReadRemoteClipboard: () => void;
  onRequestControl: () => void;
  onOpenFileTransfer: () => void;
  activeFileTaskCount?: number;
  onOpenDiagnostics: () => void;
  onSelectTouchMode: (mode: TouchInputMode) => void;
  onToggleZoom: () => void;
  onTogglePanMode: () => void;
  onToggleKeybar: () => void;
  gameModeEnabled?: boolean;
  connectedGamepadCount?: number;
  onToggleGameMode?: () => void;
  onAndroidAction?: (action: AndroidNavAction) => void;
  onToggleFullscreen: () => void;
  onToggleOrientation?: () => void;
  onSpecialCombo: (combo: SpecialCombo) => void;
  pcUpdate?: PcUpdateState;
  onCheckUpdate?: () => void;
  onDisconnect: () => void;
}

const MOBILE_PAGES = [
  { id: "input", icon: "👆", label: "操控" },
  { id: "display", icon: "🎬", label: "画质" },
  { id: "transfer", icon: "📁", label: "文件" },
  { id: "system", icon: "⚙️", label: "系统" },
] as const;

function gestureSeenKey(mode: TouchInputMode): string {
  return `litedesk_gesture_tip_seen_${mode}_v1`;
}

export const FloatingToolbar: React.FC<Props> = ({
  platform,
  hostName,
  hud,
  streamSettings,
  audioEnabled,
  clipboardEnabled,
  touchMode,
  zoomScale,
  panMode,
  showKeybar,
  fullscreen,
  onChangeQualityPreset,
  onChangeTargetFps,
  onToggleAutoAdapt,
  onReconnect,
  onToggleAudio,
  onToggleClipboard,
  onSendLocalClipboard,
  onReadRemoteClipboard,
  onRequestControl,
  onOpenFileTransfer,
  activeFileTaskCount = 0,
  onOpenDiagnostics,
  onSelectTouchMode,
  onToggleZoom,
  onTogglePanMode,
  onToggleKeybar,
  gameModeEnabled = false,
  connectedGamepadCount = 0,
  onToggleGameMode,
  onAndroidAction,
  onToggleFullscreen,
  onToggleOrientation,
  onSpecialCombo,
  pcUpdate,
  onCheckUpdate,
  onDisconnect,
}) => {
  const [expanded, setExpanded] = useState(false);
  const [showGestureGuide, setShowGestureGuide] = useState(false);
  const [mobilePageIdx, setMobilePageIdx] = useState(0);
  const swipeStartRef = useRef<{ x: number; y: number } | null>(null);

  const isMobile = platform === "android";
  const isAndroidTarget = (hud.hostOs || "").toLowerCase() === "android";
  const zoomed = zoomScale > 1.01;
  const isViewer = hud.role === "viewer";

  // MOB-03 #2: Show concise dismissible gesture tip once per touch mode on mobile.
  useEffect(() => {
    if (!isMobile) return;
    try {
      const seen = localStorage.getItem(gestureSeenKey(touchMode)) === "1";
      if (!seen) {
        setShowGestureGuide(true);
      }
    } catch {
      // Ignore storage errors
    }
  }, [isMobile, touchMode]);

  const scrollToMobilePage = (idx: number) => {
    const clamped = Math.max(0, Math.min(MOBILE_PAGES.length - 1, idx));
    setMobilePageIdx(clamped);
  };

  const handleMobileTouchStart = (e: React.TouchEvent<HTMLDivElement>) => {
    if (e.touches.length !== 1) {
      swipeStartRef.current = null;
      return;
    }
    swipeStartRef.current = {
      x: e.touches[0].clientX,
      y: e.touches[0].clientY,
    };
  };

  const handleMobileTouchEnd = (e: React.TouchEvent<HTMLDivElement>) => {
    const start = swipeStartRef.current;
    swipeStartRef.current = null;
    if (!start || e.changedTouches.length !== 1) return;
    const dx = e.changedTouches[0].clientX - start.x;
    const dy = e.changedTouches[0].clientY - start.y;
    if (Math.abs(dx) >= 56 && Math.abs(dx) > Math.abs(dy) * 1.45) {
      scrollToMobilePage(mobilePageIdx + (dx < 0 ? 1 : -1));
    }
  };

  const dismissGestureGuide = () => {
    setShowGestureGuide(false);
    try {
      localStorage.setItem(gestureSeenKey(touchMode), "1");
    } catch {
      // Ignore
    }
  };

  const tier = hud.qualityTier ?? "measuring";
  const tierMeta = QUALITY_TIER_META[tier];

  const bitrateLabel =
    hud.bitrateKbps >= 1000
      ? `${(hud.bitrateKbps / 1000).toFixed(1)} Mbps`
      : `${hud.bitrateKbps} kbps`;

  // Priority safety tag (MOB-01 #2: safety/pause/poor state surfaces first on mobile)
  const priorityAlert = hud.inputPaused
    ? { text: "⏸ 输入已暂停", cls: "hud-lock-tag" }
    : isViewer
      ? { text: "👁 仅查看", cls: "hud-viewer-tag" }
      : hud.remoteMouseDisabled && hud.remoteKeyboardDisabled
        ? { text: "🚫 鼠键已禁", cls: "hud-lock-tag" }
        : hud.remoteMouseDisabled
          ? { text: "🚫 鼠标已禁", cls: "hud-lock-tag" }
          : hud.remoteKeyboardDisabled
            ? { text: "🚫 键盘已禁", cls: "hud-lock-tag" }
            : clipboardEnabled && hud.permissions.clipboard
              ? { text: "📋 同步中", cls: "hud-clip-tag" }
              : hud.isSecureDesktop
                ? {
                    text: hud.permissions.admin ? "UAC" : "UAC(受限)",
                    cls: "hud-uac",
                  }
                : null;

  return (
    <div
      className={`hud-wrapper ${isMobile ? "mobile-hud" : ""}`}
      onPointerDown={(e) => e.stopPropagation()}
      onTouchStart={(e) => e.stopPropagation()}
    >
      {/* ==================== 统一单条顶部悬浮操控栏（整洁对齐、不换行、一键进游戏模式） ==================== */}
      <div className="hud-top-row unified-hud-bar">
        <button
          type="button"
          className="hud-status-seg"
          onClick={() => setExpanded((v) => !v)}
          title={hostName || "远端设备"}
        >
          <span
            className="hud-quality-dot"
            style={{ background: tierMeta.color }}
          />
          <strong className="hud-host-name">{hostName || "电脑"}</strong>
          {!isMobile && (
            <span className="hud-metric-subtle">
              {hud.rttMs}ms · {Math.round(hud.fps)}fps
            </span>
          )}
          {priorityAlert && (
            <span className={priorityAlert.cls}>{priorityAlert.text}</span>
          )}
          {!isMobile && hud.activeClients > 1 && (
            <span className="hud-multi-tag">👥 {hud.activeClients}</span>
          )}
          {connectedGamepadCount > 0 && (
            <span className="hud-clip-tag">🎮</span>
          )}
          {isAndroidTarget && (
            <span className="hud-multi-tag">📱 手机</span>
          )}
          {zoomed && (
            <span className="hud-zoom-tag">{zoomScale.toFixed(1)}x</span>
          )}
        </button>

        <span className="hud-divider" aria-hidden="true" />

        {!isViewer && !isAndroidTarget && onToggleGameMode && (
          <button
            type="button"
            className={`hud-bar-btn hud-game-btn ${gameModeEnabled ? "active" : ""}`}
            title={
              isMobile
                ? "开启/关闭手机游戏虚拟摇杆与手柄模式"
                : "开启/关闭 PC 游戏模式（隐藏并锁定本机鼠标防划出，360°视角，按 Ctrl+Alt 释放）"
            }
            onClick={(e) => {
              e.stopPropagation();
              (e.currentTarget as HTMLButtonElement).blur();
              setExpanded(false);
              onToggleGameMode();
            }}
          >
            {isMobile
              ? gameModeEnabled
                ? "🎮 游戏中"
                : "🎮 游戏"
              : gameModeEnabled
                ? "🔒 锁鼠中"
                : "🎮 游戏"}
          </button>
        )}

        {isViewer && (
          <button
            type="button"
            className="hud-bar-btn hud-control-btn"
            onClick={(e) => {
              e.stopPropagation();
              onRequestControl();
            }}
          >
            ✋ {isMobile ? "控权" : "申请控制"}
          </button>
        )}

        <button
          type="button"
          className={`hud-bar-btn hud-tools-btn ${expanded ? "active" : ""}`}
          onClick={(e) => {
            e.stopPropagation();
            setExpanded((v) => !v);
          }}
        >
          {expanded ? "▲ 收起" : "⚙ 工具"}
        </button>

        {!isMobile && (
          <button
            type="button"
            className="hud-bar-btn"
            onClick={(e) => {
              e.stopPropagation();
              onReconnect();
            }}
          >
            🔄 重连
          </button>
        )}

        <button
          type="button"
          className="hud-bar-btn hud-disconnect-btn"
          onClick={(e) => {
            e.stopPropagation();
            onDisconnect();
          }}
        >
          ✕ 断开
        </button>
      </div>

      {/* ==================== MOB-03 #2：首次触控手势轻提示卡片 ==================== */}
      {isMobile && showGestureGuide && !expanded && (
        <div className="gesture-tip-card">
          <div className="gesture-tip-head">
            <strong>
              {touchMode === "touchpad"
                ? "🖱️ 触控板模式手势说明"
                : "👆 直触屏模式手势说明"}
            </strong>
            <button
              type="button"
              className="tb-btn"
              onClick={dismissGestureGuide}
            >
              知道了
            </button>
          </div>
          {touchMode === "touchpad" ? (
            <ul className="gesture-tip-list">
              <li>单指滑动：移动光标 · 单指轻点：左键</li>
              <li>双指轻点：右键 · 双击按住拖动：拖拽/框选</li>
              <li>双指上下滑：鼠标滚轮 · 双指捏合：缩放与拖屏</li>
            </ul>
          ) : (
            <ul className="gesture-tip-list">
              <li>点哪按哪：精确左键点击与直接拖动</li>
              <li>双指轻点：右键 · 双指上下滑：滚轮</li>
              <li>双指捏合放大后，可用单指拖屏或双指平移画面</li>
            </ul>
          )}
        </div>
      )}

      {/* ==================== MOB-05：手机端展开面板（单一顶部标签 + 面板内上下滚动，左右滑动仅作增强） ==================== */}
      {expanded && isMobile && (
        <div className="toolbar-panel mobile-paged-panel">
          {/* 顶部一行状态 + 诊断 */}
          <div className="tb-mobile-head">
            <div className="tb-mobile-status">
              <strong style={{ color: tierMeta.color }}>{tierMeta.label}</strong>
              <span>
                {hud.connectionType} · {hud.rttMs}ms · {Math.round(hud.fps)}fps · {bitrateLabel}
              </span>
            </div>
            <button
              type="button"
              className="tb-btn connect-chip tb-compact-btn"
              onClick={() => {
                setExpanded(false);
                onOpenDiagnostics();
              }}
            >
              📊 诊断
            </button>
          </div>

          {/* 单一主导航：4 分类顶部标签栏（每项 >= 44x44px） */}
          <div className="tb-pager-tabs" role="tablist" aria-label="工具分类">
            {MOBILE_PAGES.map((p, idx) => (
              <button
                key={p.id}
                type="button"
                role="tab"
                aria-selected={mobilePageIdx === idx}
                className={`tb-pager-tab ${mobilePageIdx === idx ? "active" : ""}`}
                onClick={() => scrollToMobilePage(idx)}
              >
                <span>{p.icon}</span>
                <span>{p.label}</span>
                {p.id === "transfer" && activeFileTaskCount > 0 && (
                  <span className="tb-pager-badge">{activeFileTaskCount}</span>
                )}
              </button>
            ))}
          </div>

          {/* 面板内容区（严格单列上下滚动 + 轻触左右滑动切页，彻底杜绝横屏左右错位与按钮裁切） */}
          <div
            className="tb-mobile-body"
            onTouchStart={handleMobileTouchStart}
            onTouchEnd={handleMobileTouchEnd}
          >
            {mobilePageIdx === 0 && (
              <div className="tb-mobile-page">
                <div className="tb-slide-row-full">
                  <div
                    className="tb-segmented touch-mode-seg full-width"
                    role="radiogroup"
                    aria-label="触控模式"
                  >
                    <button
                      type="button"
                      role="radio"
                      aria-checked={touchMode === "touchpad"}
                      className={`tb-seg-btn ${touchMode === "touchpad" ? "active" : ""}`}
                      onClick={() => onSelectTouchMode("touchpad")}
                    >
                      🖱️ 触控板
                    </button>
                    <button
                      type="button"
                      role="radio"
                      aria-checked={touchMode === "direct"}
                      className={`tb-seg-btn ${touchMode === "direct" ? "active" : ""}`}
                      onClick={() => onSelectTouchMode("direct")}
                    >
                      👆 直触屏
                    </button>
                  </div>
                </div>

                <div className="tb-mobile-grid">
                  {!isViewer && onToggleGameMode && !isAndroidTarget && (
                    <button
                      type="button"
                      className={`tb-btn span-2 ${gameModeEnabled ? "active" : "connect-chip"}`}
                      onClick={() => {
                        setExpanded(false);
                        onToggleGameMode();
                      }}
                    >
                      {gameModeEnabled
                        ? "🎮 关闭游戏模式（返回触控板）"
                        : "🎮 开启游戏模式（WASD 摇杆 + 手柄）"}
                    </button>
                  )}
                  {!isViewer && (
                    <button
                      type="button"
                      className={`tb-btn ${showKeybar ? "active" : ""}`}
                      onClick={onToggleKeybar}
                    >
                      ⌨️ {showKeybar ? "隐藏键盘栏" : "显示键盘栏"}
                    </button>
                  )}
                  <button
                    type="button"
                    className={`tb-btn ${zoomed ? "active" : ""}`}
                    onClick={onToggleZoom}
                  >
                    {zoomed ? `🔍 还原 (${zoomScale.toFixed(1)}x)` : "🔍 放大 2x"}
                  </button>
                  {zoomed && (
                    <button
                      type="button"
                      className={`tb-btn ${panMode ? "active" : ""}`}
                      onClick={onTogglePanMode}
                    >
                      {panMode ? "🖐 拖屏中" : "🖐 单指拖屏"}
                    </button>
                  )}
                  <button
                    type="button"
                    className={`tb-btn ${zoomed ? "" : "span-2"}`}
                    onClick={() => {
                      setExpanded(false);
                      setShowGestureGuide(true);
                    }}
                  >
                    ？手势说明
                  </button>
                </div>
              </div>
            )}

            {mobilePageIdx === 1 && (
              <div className="tb-mobile-page">
                <div className="tb-slide-control-row">
                  <span className="tb-stream-label">画质</span>
                  <div className="tb-segmented flex-1">
                    {QUALITY_PRESETS.map((q) => (
                      <button
                        key={q.id}
                        type="button"
                        className={`tb-seg-btn ${
                          streamSettings.qualityPreset === q.id ? "active" : ""
                        }`}
                        onClick={() => onChangeQualityPreset(q.id)}
                      >
                        {q.label}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="tb-slide-control-row">
                  <span className="tb-stream-label">帧率</span>
                  <div className="tb-segmented flex-1">
                    {FPS_PRESETS.map((fps) => (
                      <button
                        key={fps}
                        type="button"
                        className={`tb-seg-btn ${
                          streamSettings.targetFps === fps ? "active" : ""
                        }`}
                        onClick={() => onChangeTargetFps(fps)}
                      >
                        {fps}帧
                      </button>
                    ))}
                  </div>
                </div>

                <div className="tb-mobile-grid">
                  <button
                    type="button"
                    className={`tb-btn ${streamSettings.autoAdapt ? "active" : ""}`}
                    onClick={onToggleAutoAdapt}
                  >
                    ⚡ 低延迟：{streamSettings.autoAdapt ? "开" : "关"}
                  </button>
                  <button
                    type="button"
                    className={`tb-btn ${
                      audioEnabled && hud.permissions.audio ? "active" : ""
                    }`}
                    disabled={!hud.permissions.audio}
                    onClick={onToggleAudio}
                  >
                    {!hud.permissions.audio
                      ? "🔇 未授权声音"
                      : audioEnabled
                        ? "🔊 声音：开"
                        : "🔇 声音：关"}
                  </button>
                  {onToggleOrientation && (
                    <button
                      type="button"
                      className="tb-btn"
                      onClick={onToggleOrientation}
                    >
                      🔄 切换横竖屏
                    </button>
                  )}
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={onToggleFullscreen}
                  >
                    {fullscreen ? "退出全屏" : "⛶ 全屏画面"}
                  </button>
                </div>
              </div>
            )}

            {mobilePageIdx === 2 && (
              <div className="tb-mobile-page">
                <div className="tb-mobile-grid">
                  <button
                    type="button"
                    className={`tb-btn span-2 ${
                      hud.permissions.fileTransfer ? "connect-chip" : ""
                    }`}
                    onClick={() => {
                      setExpanded(false);
                      onOpenFileTransfer();
                    }}
                  >
                    {hud.permissions.fileTransfer
                      ? activeFileTaskCount > 0
                        ? `📁 安全文件传输 (${activeFileTaskCount} 个进行中)`
                        : "📁 打开安全文件传输（上传 / 下载）"
                      : "📁 文件传输未授权 🔒（点击查看说明）"}
                  </button>
                  <button
                    type="button"
                    className="tb-btn"
                    disabled={!hud.permissions.clipboard}
                    onClick={onSendLocalClipboard}
                  >
                    📤 发送剪贴板
                  </button>
                  <button
                    type="button"
                    className="tb-btn"
                    disabled={!hud.permissions.clipboard}
                    onClick={onReadRemoteClipboard}
                  >
                    📥 读取剪贴板
                  </button>
                  <button
                    type="button"
                    className={`tb-btn span-2 ${
                      clipboardEnabled && hud.permissions.clipboard ? "active" : ""
                    }`}
                    disabled={!hud.permissions.clipboard}
                    onClick={onToggleClipboard}
                  >
                    {!hud.permissions.clipboard
                      ? "📋 本次会话未授权剪贴板"
                      : clipboardEnabled
                        ? "📋 本次自动同步剪贴板：已开启"
                        : "📋 本次自动同步剪贴板：默认关闭"}
                  </button>
                </div>
              </div>
            )}

            {mobilePageIdx === 3 && (
              <div className="tb-mobile-page">
                <div className="tb-mobile-grid">
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={() => {
                      setExpanded(false);
                      onReconnect();
                    }}
                  >
                    🔄 重新连接
                  </button>
                  {!isViewer && isAndroidTarget && onAndroidAction && (
                    <>
                      <button
                        type="button"
                        className="tb-btn"
                        onClick={() => onAndroidAction("back")}
                      >
                        ◀ 返回
                      </button>
                      <button
                        type="button"
                        className="tb-btn"
                        onClick={() => onAndroidAction("home")}
                      >
                        ● 主页
                      </button>
                      <button
                        type="button"
                        className="tb-btn"
                        onClick={() => onAndroidAction("recents")}
                      >
                        ▢ 多任务
                      </button>
                      <button
                        type="button"
                        className="tb-btn"
                        onClick={() => onAndroidAction("notifications")}
                      >
                        🔔 通知栏
                      </button>
                    </>
                  )}
                  {!isViewer && !isAndroidTarget && (
                    <>
                      <button
                        type="button"
                        className="tb-btn"
                        onClick={() => onSpecialCombo("show_desktop")}
                      >
                        🖥️ 显示桌面
                      </button>
                      <button
                        type="button"
                        className="tb-btn"
                        disabled={!hud.permissions.admin}
                        onClick={() => onSpecialCombo("task_manager")}
                      >
                        任务管理器{!hud.permissions.admin ? " 🔒" : ""}
                      </button>
                      <button
                        type="button"
                        className="tb-btn"
                        disabled={!hud.permissions.admin}
                        onClick={() => onSpecialCombo("lock_screen")}
                      >
                        锁屏{!hud.permissions.admin ? " 🔒" : ""}
                      </button>
                    </>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>
      )}

      {/* ==================== 桌面 PC 端展开面板（分组清晰 + 支持上下滚动） ==================== */}
      {expanded && !isMobile && (
        <div className="toolbar-panel grouped">
          <div className="tb-diag-strip">
            <div className="tb-diag-summary">
              <strong style={{ color: tierMeta.color }}>{tierMeta.label}</strong>
              <span>
                {hud.connectionType} · 实测 {hud.rttMs}ms ·{" "}
                {Math.round(hud.fps)}fps · {bitrateLabel}
              </span>
              {hud.controllerName && (
                <span>· 控制者：{hud.controllerName}</span>
              )}
            </div>
            <button
              type="button"
              className="tb-btn connect-chip"
              onClick={() => {
                setExpanded(false);
                onOpenDiagnostics();
              }}
            >
              📊 连接诊断
            </button>
          </div>

          {isAndroidTarget && !isViewer && onAndroidAction && (
            <div className="tb-group">
              <div className="tb-group-title">📱 远端手机系统控制</div>
              <div className="tb-group-row">
                <button type="button" className="tb-btn" onClick={() => onAndroidAction("back")}>
                  ◀ 返回
                </button>
                <button type="button" className="tb-btn" onClick={() => onAndroidAction("home")}>
                  ● 主页
                </button>
                <button type="button" className="tb-btn" onClick={() => onAndroidAction("recents")}>
                  ▢ 多任务
                </button>
                <button type="button" className="tb-btn" onClick={() => onAndroidAction("notifications")}>
                  🔔 通知栏
                </button>
                <button type="button" className="tb-btn" onClick={() => onAndroidAction("quick_settings")}>
                  ⚡ 快捷开关
                </button>
                <button type="button" className="tb-btn" onClick={() => onAndroidAction("lock_screen")}>
                  🔒 锁屏
                </button>
              </div>
            </div>
          )}

          {!isAndroidTarget && !isViewer && onToggleGameMode && (
            <div className="tb-group">
              <div className="tb-group-title">
                🎮 游戏手柄（{connectedGamepadCount > 0 ? `已连 ${connectedGamepadCount} 个手柄` : "插入手柄自动识别"}）
              </div>
              <div className="tb-group-row">
                <button
                  type="button"
                  className={`tb-btn ${gameModeEnabled ? "active" : ""}`}
                  onClick={() => {
                    setExpanded(false);
                    onToggleGameMode();
                  }}
                >
                  {gameModeEnabled ? "🎮 关闭虚拟摇杆/手柄面板" : "🎮 打开游戏模式 / 手柄设置"}
                </button>
              </div>
            </div>
          )}

          <div className="tb-group">
            <div className="tb-group-title">画面与声音</div>
            <div className="tb-stream-row">
              <span className="tb-stream-label">画质</span>
              <div className="tb-segmented">
                {QUALITY_PRESETS.map((q) => (
                  <button
                    key={q.id}
                    type="button"
                    className={`tb-seg-btn ${
                      streamSettings.qualityPreset === q.id ? "active" : ""
                    }`}
                    onClick={() => onChangeQualityPreset(q.id)}
                  >
                    {q.label}
                  </button>
                ))}
              </div>
            </div>

            <div className="tb-stream-row">
              <span className="tb-stream-label">帧率</span>
              <div className="tb-segmented">
                {FPS_PRESETS.map((fps) => (
                  <button
                    key={fps}
                    type="button"
                    className={`tb-seg-btn ${
                      streamSettings.targetFps === fps ? "active" : ""
                    }`}
                    onClick={() => onChangeTargetFps(fps)}
                  >
                    {fps}帧
                  </button>
                ))}
              </div>
              <button
                type="button"
                className={`tb-btn tb-adapt-btn ${
                  streamSettings.autoAdapt ? "active" : ""
                }`}
                onClick={onToggleAutoAdapt}
              >
                {streamSettings.autoAdapt
                  ? "⚡ 优先低延迟：开"
                  : "⚡ 优先低延迟：关"}
              </button>
            </div>

            <div className="tb-group-row">
              <button
                type="button"
                className={`tb-btn ${
                  audioEnabled && hud.permissions.audio ? "active" : ""
                }`}
                disabled={!hud.permissions.audio}
                onClick={onToggleAudio}
              >
                {!hud.permissions.audio
                  ? "🔇 未授权声音"
                  : audioEnabled
                    ? "🔊 桌面声音：开"
                    : "🔇 桌面声音：关"}
              </button>
              <button
                type="button"
                className="tb-btn"
                onClick={onToggleFullscreen}
              >
                {fullscreen ? "退出全屏" : "⛶ 全屏"}
              </button>
            </div>
          </div>

          <div className="tb-group">
            <div className="tb-group-title">剪贴板与安全文件</div>
            <div className="tb-group-row">
              <button
                type="button"
                className={`tb-btn ${
                  hud.permissions.fileTransfer ? "connect-chip" : ""
                }`}
                onClick={() => {
                  setExpanded(false);
                  onOpenFileTransfer();
                }}
              >
                {hud.permissions.fileTransfer
                  ? activeFileTaskCount > 0
                    ? `📁 文件传输 (${activeFileTaskCount})`
                    : "📁 文件传输"
                  : "📁 文件未授权 🔒"}
              </button>
              <button
                type="button"
                className="tb-btn"
                disabled={!hud.permissions.clipboard}
                onClick={onSendLocalClipboard}
              >
                📤 发送剪贴板
              </button>
              <button
                type="button"
                className="tb-btn"
                disabled={!hud.permissions.clipboard}
                onClick={onReadRemoteClipboard}
              >
                📥 读取剪贴板
              </button>
              <button
                type="button"
                className={`tb-btn ${
                  clipboardEnabled && hud.permissions.clipboard ? "active" : ""
                }`}
                disabled={!hud.permissions.clipboard}
                onClick={onToggleClipboard}
              >
                {!hud.permissions.clipboard
                  ? "📋 剪贴板未授权"
                  : clipboardEnabled
                    ? "📋 自动同步：开"
                    : "📋 自动同步：关"}
              </button>
            </div>
          </div>

          <div className="tb-group system-group">
            <div className="tb-group-title">系统与会话操作</div>
            <div className="tb-group-row">
              <button
                type="button"
                className="tb-btn"
                onClick={() => {
                  setExpanded(false);
                  onReconnect();
                }}
              >
                🔄 重新连接
              </button>
              {!isViewer && (
                <>
                  <button
                    type="button"
                    className="tb-btn"
                    onClick={() => onSpecialCombo("show_desktop")}
                  >
                    显示桌面
                  </button>
                  <button
                    type="button"
                    className="tb-btn"
                    disabled={!hud.permissions.admin}
                    onClick={() => onSpecialCombo("task_manager")}
                  >
                    任务管理器{!hud.permissions.admin ? " 🔒" : ""}
                  </button>
                  <button
                    type="button"
                    className="tb-btn"
                    disabled={!hud.permissions.admin}
                    onClick={() => onSpecialCombo("lock_screen")}
                  >
                    锁屏{!hud.permissions.admin ? " 🔒" : ""}
                  </button>
                </>
              )}
              {pcUpdate?.supported && onCheckUpdate && (
                <button
                  type="button"
                  className={`tb-btn ${
                    pcUpdate.phase === "available" || pcUpdate.phase === "ready"
                      ? "active"
                      : ""
                  }`}
                  onClick={onCheckUpdate}
                >
                  {pcUpdate.phase === "available" || pcUpdate.phase === "ready"
                    ? `⬆ 更新 v${pcUpdate.info?.versionName ?? ""}`
                    : "检查更新"}
                </button>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
