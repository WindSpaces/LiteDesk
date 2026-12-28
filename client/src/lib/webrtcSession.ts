import {
  DC_CONTROL_RELIABLE,
  DC_FILE_TRANSFER,
  DC_INPUT_FAST,
  STANDARD_CONTROL_PERMISSIONS,
  encodeGamepadState,
  encodeMouseMoveAbs,
  encodeMouseMoveRel,
  encodeMouseWheel,
  type AndroidNavAction,
  type ConnectionProfile,
  type ControlMessage,
  type GamepadStatePayload,
  type HostCapabilities,
  type HudStats,
  type IceServerConfig,
  type MouseButton,
  type QualityMode,
  type SessionPermissions,
  type SessionRole,
  type SignalMessage,
  type SpecialCombo,
  type StreamSettings,
} from "../types/protocol";
import {
  ConnectionQualityTracker,
  type ConnectionQualityTier,
} from "./connectionQuality";
import { isTerminalDisconnectReason } from "./errorGuide";
import { FileTransferClient } from "./fileTransfer";
import { createSignalingBridge, type SignalingBridge } from "./signaling";
import {
  AdaptiveStreamController,
  extractStreamSettings,
} from "./streamQuality";

export type SessionPhase =
  | "idle"
  | "signaling"
  | "waiting_approval"
  | "negotiating"
  | "connected"
  | "error";

export interface SessionCallbacks {
  onPhaseChange: (phase: SessionPhase, statusText: string) => void;
  onRemoteStream: (stream: MediaStream) => void;
  onHudUpdate: (stats: HudStats) => void;
  onRemoteClipboard: (text: string) => void;
  onClipboardOnce?: (text: string) => void;
  onPermissionsSync?: (
    role: SessionRole,
    permissions: SessionPermissions,
    controllerName: string,
    inputPaused: boolean
  ) => void;
  onTrustGrant?: (
    deviceKeyId: string,
    trustToken: string,
    hostDeviceId: string,
    hostName: string
  ) => void;
  onResumeGrant?: (
    resumeToken: string,
    expiresAtMs: number,
    windowSecs: number
  ) => void;
  onHostInfo: (hostName: string, capabilities?: HostCapabilities) => void;
  onGamepadRumble?: (
    padIndex: number,
    largeMotor: number,
    smallMotor: number
  ) => void;
  onTransientState?: (message: string | null) => void;
  onInterrupted: (reason: string, terminal: boolean) => void;
}

const DISCONNECT_GRACE_MS = 4000;

export class RemoteSessionController {
  private signal: SignalingBridge;
  private pc: RTCPeerConnection | null = null;
  private dcFast: RTCDataChannel | null = null;
  private dcCtrl: RTCDataChannel | null = null;
  private files = new FileTransferClient();
  private sessionId: string | null = null;
  private statsTimer: number | null = null;
  private graceTimer: number | null = null;
  private pingSeq = 0;
  private abr = new AdaptiveStreamController({
    qualityPreset: "hd",
    targetFps: 60,
    autoAdapt: true,
  });
  // PRIV-01 & PRIV-02: Both auto clipboard sync and desktop audio start strictly OFF.
  private clipboardAutoSync = false;
  private audioEnabled = false;
  private pendingClipboardRead = false;
  private lastRemoteClip = "";
  private lastSentClip = "";
  private closed = false;
  private interruptedNotified = false;
  private isResumeAttempt = false;
  private clientVideoFps = 0;
  private webrtcRttMs = 0;
  private isRelayRoute = false;
  private prevPacketsLost = 0;
  private prevPacketsRecv = 0;
  private prevJbDelay = 0;
  private prevJbEmitted = 0;
  private latestPacketLossPct = 0;
  private latestJitterMs = 0;
  private latestJitterBufferMs = 0;
  private qualityTracker = new ConnectionQualityTracker();

  private hud: HudStats = {
    rttMs: 0,
    encodeMs: 0,
    fps: 0,
    bitrateKbps: 0,
    encoderName: "检测中",
    width: 0,
    height: 0,
    connectionType: "探测中",
    isSecureDesktop: false,
    packetLossPct: 0,
    jitterMs: 0,
    autoAdapted: false,
    effectiveQualityLabel: "",
    remoteMouseDisabled: false,
    remoteKeyboardDisabled: false,
    activeClients: 1,
    role: "controller",
    permissions: { ...STANDARD_CONTROL_PERMISSIONS },
    controllerName: "",
    inputPaused: false,
    qualityTier: "measuring",
  };

  constructor(private readonly callbacks: SessionCallbacks) {
    this.signal = createSignalingBridge();
    this.signal.onMessage((msg) => void this.handleSignal(msg));
    this.signal.onClosed((reason) => {
      if (this.closed || this.interruptedNotified) return;
      if (this.pc?.connectionState !== "connected") {
        this.emitInterrupted(`signaling_closed: ${reason}`, false);
      }
    });
  }

  async connect(
    profile: ConnectionProfile,
    initialPrefs?: { audioEnabled?: boolean; clipboardAutoSync?: boolean }
  ): Promise<void> {
    this.closed = false;
    this.interruptedNotified = false;
    this.isResumeAttempt = Boolean(profile.resumeToken?.trim());
    this.audioEnabled = Boolean(initialPrefs?.audioEnabled);
    this.clipboardAutoSync = Boolean(initialPrefs?.clipboardAutoSync);
    this.pendingClipboardRead = false;
    this.qualityTracker.reset();
    const settings = extractStreamSettings(profile);
    const dec = this.abr.setCeiling(settings, this.isRelayRoute);
    this.hud.effectiveQualityLabel = dec.effectiveLabel;
    this.hud.autoAdapted = dec.autoAdapted;
    this.callbacks.onPhaseChange(
      "signaling",
      this.isResumeAttempt
        ? "正在使用原会话恢复凭据自动重连..."
        : "正在连接云端信令服务器并验证凭据..."
    );
    try {
      await this.signal.connect(profile);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      this.emitInterrupted(msg, isTerminalDisconnectReason(msg));
      throw err;
    }
  }

  getFileTransferClient(): FileTransferClient {
    return this.files;
  }

  async disconnect(reason = "client_closed"): Promise<void> {
    this.closed = true;
    this.clearGraceTimer();
    this.releaseAllKeys();
    this.files.revokePending("会话已结束，未开始的传输权限已自动撤销");
    if (this.statsTimer !== null) {
      window.clearInterval(this.statsTimer);
      this.statsTimer = null;
    }
    if (this.sessionId && reason !== "peer_ended") {
      await this.signal
        .send({ type: "session_end", session_id: this.sessionId, reason })
        .catch(() => {});
    }
    this.sessionId = null;
    this.dcFast?.close();
    this.dcCtrl?.close();
    this.pc?.close();
    this.dcFast = null;
    this.dcCtrl = null;
    this.pc = null;
    await this.signal.disconnect().catch(() => {});
  }

  setClipboardAutoSync(enabled: boolean): void {
    this.clipboardAutoSync = enabled;
    this.sendControl({ type: "set_clipboard_auto_sync", enabled });
  }

  sendClipboardOnce(text: string): void {
    if (!text) return;
    this.lastSentClip = text;
    this.sendControl({ type: "clipboard_once", text });
  }

  requestClipboardRead(): void {
    this.pendingClipboardRead = true;
    this.sendControl({ type: "request_clipboard_read" });
  }

  requestControl(): void {
    this.sendControl({ type: "request_control" });
  }

  sendMouseMoveAbs(xNorm: number, yNorm: number): void {
    if (this.dcFast?.readyState === "open") {
      this.dcFast.send(encodeMouseMoveAbs(xNorm, yNorm));
    }
  }

  sendMouseMoveRel(dx: number, dy: number): void {
    if (this.dcFast?.readyState === "open") {
      this.dcFast.send(encodeMouseMoveRel(dx, dy));
    }
  }

  sendMouseWheel(dx: number, dy: number): void {
    if (this.dcFast?.readyState === "open") {
      this.dcFast.send(encodeMouseWheel(dx, dy));
    }
  }

  sendMouseButton(
    button: MouseButton,
    pressed: boolean,
    xNorm?: number,
    yNorm?: number
  ): void {
    this.sendControl({
      type: "mouse_button",
      button,
      pressed,
      x_norm: xNorm !== undefined ? Math.round(xNorm) : undefined,
      y_norm: yNorm !== undefined ? Math.round(yNorm) : undefined,
    });
  }

  sendKey(code: string, pressed: boolean): void {
    this.sendControl({ type: "key_event", code, pressed });
  }

  releaseAllKeys(): void {
    this.sendControl({ type: "release_all_keys" });
  }

  sendText(text: string): void {
    if (!text) return;
    this.sendControl({ type: "text_input", text });
  }

  /**
   * Automatic clipboard sync send (PRIV-01: strictly no-op unless auto-sync is explicitly enabled).
   */
  sendClipboardAuto(text: string): void {
    if (
      !this.clipboardAutoSync ||
      !this.hud.permissions.clipboard ||
      !text ||
      text === this.lastRemoteClip ||
      text === this.lastSentClip
    ) {
      return;
    }
    this.lastSentClip = text;
    this.sendControl({ type: "clipboard_sync", text });
  }

  setQualityMode(mode: QualityMode): void {
    const next: StreamSettings = {
      qualityPreset: mode === "smooth_low_latency" ? "hd" : "ultra",
      targetFps: mode === "smooth_low_latency" ? 60 : 30,
      autoAdapt: this.abr.getCeiling().autoAdapt,
    };
    this.setStreamSettings(next);
  }

  setStreamSettings(settings: StreamSettings): void {
    const decision = this.abr.setCeiling(settings, this.isRelayRoute);
    this.hud = {
      ...this.hud,
      autoAdapted: decision.autoAdapted,
      effectiveQualityLabel: decision.effectiveLabel,
    };
    this.sendControl({
      type: "set_quality_mode",
      ...decision.payload,
    });
    this.callbacks.onHudUpdate({ ...this.hud });
  }

  setAudioEnabled(enabled: boolean): void {
    this.audioEnabled = enabled;
    this.sendControl({ type: "set_audio_enabled", enabled });
  }

  requestKeyframe(): void {
    this.sendControl({ type: "request_keyframe" });
  }

  triggerSpecialCombo(combo: SpecialCombo): void {
    this.sendControl({ type: "trigger_special_combo", combo });
  }

  sendAndroidAction(action: AndroidNavAction): void {
    this.sendControl({ type: "android_action", action });
  }

  sendGamepadState(gp: GamepadStatePayload, reliable = false): void {
    if (!reliable && this.dcFast?.readyState === "open") {
      this.dcFast.send(encodeGamepadState(gp));
      return;
    }
    this.sendControl({ type: "gamepad_state", ...gp });
  }

  private clearGraceTimer(): void {
    if (this.graceTimer !== null) {
      window.clearTimeout(this.graceTimer);
      this.graceTimer = null;
    }
  }

  private emitInterrupted(reason: string, terminal: boolean): void {
    if (this.closed || this.interruptedNotified) return;
    this.interruptedNotified = true;
    this.clearGraceTimer();
    this.callbacks.onTransientState?.(null);
    this.callbacks.onInterrupted(reason, terminal);
  }

  private sendControl(msg: ControlMessage): void {
    if (this.dcCtrl?.readyState === "open") {
      this.dcCtrl.send(JSON.stringify(msg));
    }
  }

  private async handleSignal(msg: SignalMessage): Promise<void> {
    if (this.closed) return;

    switch (msg.type) {
      case "session_approved": {
        this.sessionId = msg.session_id;
        this.hud = {
          ...this.hud,
          hostOs: (msg.host_capabilities?.os || "windows").toLowerCase(),
        };
        this.callbacks.onHostInfo(msg.host_name, msg.host_capabilities);
        this.callbacks.onHudUpdate({ ...this.hud });
        if (this.isResumeAttempt) {
          this.callbacks.onPhaseChange(
            "negotiating",
            `正在自动恢复与 ${msg.host_name} 的原会话通道...`
          );
        } else {
          this.callbacks.onPhaseChange(
            "waiting_approval",
            `已通过验证，正在等待 ${msg.host_name} 确认授权（请对方在被控端点击允许）...`
          );
        }
        this.setupPeerConnection(msg.session_id, msg.ice_servers);
        break;
      }

      case "sdp_offer": {
        if (!this.pc || msg.session_id !== this.sessionId) return;
        this.callbacks.onPhaseChange(
          "negotiating",
          "已获授权，正在建立加密画面通道..."
        );
        await this.pc.setRemoteDescription({ type: "offer", sdp: msg.sdp });
        const answer = await this.pc.createAnswer();
        await this.pc.setLocalDescription(answer);
        await this.signal.send({
          type: "sdp_answer",
          session_id: msg.session_id,
          sdp: answer.sdp ?? "",
        });
        break;
      }

      case "ice_candidate": {
        if (!this.pc || msg.session_id !== this.sessionId) return;
        await this.pc
          .addIceCandidate({
            candidate: msg.candidate,
            sdpMid: msg.sdp_mid ?? undefined,
            sdpMLineIndex: msg.sdp_mline_index ?? undefined,
          })
          .catch(() => {});
        break;
      }

      case "session_end": {
        if (msg.session_id === this.sessionId) {
          const terminal = isTerminalDisconnectReason(msg.reason);
          this.emitInterrupted(msg.reason, terminal);
          await this.disconnect("peer_ended");
        }
        break;
      }

      case "error": {
        const raw = `[${msg.code}] ${msg.message}`;
        this.emitInterrupted(raw, isTerminalDisconnectReason(raw));
        break;
      }
    }
  }

  private setupPeerConnection(
    sessionId: string,
    iceServers: IceServerConfig[]
  ): void {
    this.pc?.close();

    const pc = new RTCPeerConnection({
      iceServers: iceServers.map((s) => ({
        urls: s.urls,
        username: s.username,
        credential: s.credential,
      })),
    });
    this.pc = pc;

    const remoteStream = new MediaStream();

    pc.ontrack = (ev) => {
      const recv = ev.receiver as RTCRtpReceiver & {
        playoutDelayHint?: number;
        jitterBufferTarget?: number;
      };
      if (ev.track.kind === "video") {
        try {
          if ("contentHint" in ev.track) {
            ev.track.contentHint = "detail";
          }
          if ("playoutDelayHint" in recv) {
            recv.playoutDelayHint = 0.0;
          }
          if ("jitterBufferTarget" in recv) {
            recv.jitterBufferTarget = 0;
          }
        } catch {
          // Ignore unsupported browser hints
        }
      }

      if (!remoteStream.getTracks().some((t) => t.id === ev.track.id)) {
        remoteStream.addTrack(ev.track);
      }
      this.callbacks.onRemoteStream(remoteStream);
    };

    pc.onicecandidate = (ev) => {
      if (ev.candidate) {
        void this.signal.send({
          type: "ice_candidate",
          session_id: sessionId,
          candidate: ev.candidate.candidate,
          sdp_mid: ev.candidate.sdpMid,
          sdp_mline_index: ev.candidate.sdpMLineIndex,
        });
      }
    };

    pc.onconnectionstatechange = () => {
      if (this.closed) return;
      if (pc.connectionState === "connected") {
        this.clearGraceTimer();
        this.callbacks.onTransientState?.(null);
        this.callbacks.onPhaseChange("connected", "已连接");
        this.startTelemetryLoop();
      } else if (pc.connectionState === "disconnected") {
        // RL-01: 4-second grace period for brief Wi-Fi / 5G handovers before triggering reconnect.
        this.callbacks.onTransientState?.("网络短暂波动，正在等待连接自愈...");
        this.clearGraceTimer();
        this.graceTimer = window.setTimeout(() => {
          if (
            !this.closed &&
            this.pc &&
            this.pc.connectionState !== "connected"
          ) {
            this.emitInterrupted("webrtc_disconnected", false);
          }
        }, DISCONNECT_GRACE_MS);
      } else if (pc.connectionState === "failed") {
        this.emitInterrupted("webrtc_failed", false);
      }
    };

    pc.ondatachannel = (ev) => {
      const ch = ev.channel;
      if (ch.label === DC_INPUT_FAST) {
        ch.binaryType = "arraybuffer";
        this.dcFast = ch;
      } else if (ch.label === DC_CONTROL_RELIABLE) {
        this.dcCtrl = ch;
        ch.onopen = () => {
          const decision = this.abr.setCeiling(
            this.abr.getCeiling(),
            this.isRelayRoute
          );
          this.sendControl({
            type: "set_quality_mode",
            ...decision.payload,
          });
          // Sync explicit privacy choices (both default to false on brand-new connect).
          this.sendControl({
            type: "set_audio_enabled",
            enabled: this.audioEnabled,
          });
          this.sendControl({
            type: "set_clipboard_auto_sync",
            enabled: this.clipboardAutoSync,
          });
          this.requestKeyframe();
        };
        ch.onmessage = (msgEv) => this.handleControlMessage(String(msgEv.data));
      } else if (ch.label === DC_FILE_TRANSFER) {
        this.files.attachChannel(ch);
      }
    };
  }

  private handleControlMessage(raw: string): void {
    try {
      const msg = JSON.parse(raw) as ControlMessage;
      if (msg.type === "session_permissions_sync") {
        const nextRole = msg.role;
        const nextPerms = msg.permissions;
        const nextCtrl = msg.controller_name ?? "";
        const nextPaused = Boolean(msg.input_paused);
        if (!nextPerms.clipboard) {
          this.clipboardAutoSync = false;
        }
        if (!nextPerms.audio) {
          this.audioEnabled = false;
        }
        if (!nextPerms.fileTransfer) {
          this.files.revokePending("被控端已关闭本次会话的文件传输权限");
        }
        this.hud = {
          ...this.hud,
          role: nextRole,
          permissions: nextPerms,
          controllerName: nextCtrl,
          inputPaused: nextPaused,
        };
        this.callbacks.onPermissionsSync?.(
          nextRole,
          nextPerms,
          nextCtrl,
          nextPaused
        );
        this.callbacks.onHudUpdate({ ...this.hud });
      } else if (msg.type === "trust_grant") {
        this.callbacks.onTrustGrant?.(
          msg.device_key_id,
          msg.trust_token,
          msg.host_device_id,
          msg.host_name
        );
      } else if (msg.type === "session_resume_grant") {
        this.callbacks.onResumeGrant?.(
          msg.resume_token,
          msg.expires_at_ms,
          msg.window_secs
        );
      } else if (msg.type === "stats_pong") {
        const now = Date.now();
        const dcRtt = Math.max(1, now - msg.client_ts_ms);
        const measuredRtt =
          this.webrtcRttMs > 0
            ? Math.round(Math.min(dcRtt, Math.max(this.webrtcRttMs, dcRtt * 0.7)))
            : dcRtt;
        const displayFps = this.clientVideoFps > 0 ? this.clientVideoFps : msg.fps;

        const decision = this.abr.evaluate({
          rttMs: measuredRtt,
          packetLossPct: this.latestPacketLossPct,
          jitterMs: this.latestJitterMs,
          jitterBufferMs: this.latestJitterBufferMs,
          isRelay: this.isRelayRoute,
          nowMs: now,
        });
        if (decision.changed) {
          this.sendControl({
            type: "set_quality_mode",
            ...decision.payload,
          });
        }

        const nextPerms = msg.permissions ?? this.hud.permissions;
        const nextRole = msg.role ?? this.hud.role;
        const nextPaused = Boolean(msg.input_paused);
        const nextCtrlName =
          msg.controller_name !== undefined
            ? (msg.controller_name ?? "")
            : this.hud.controllerName;
        const qualityTier: ConnectionQualityTier = this.qualityTracker.update(
          measuredRtt,
          this.latestPacketLossPct,
          this.latestJitterMs
        );

        this.hud = {
          ...this.hud,
          rttMs: measuredRtt,
          encodeMs: msg.encode_ms,
          fps: displayFps,
          bitrateKbps: msg.bitrate_kbps,
          encoderName: msg.encoder_name,
          width: msg.width,
          height: msg.height,
          isSecureDesktop: msg.is_secure_desktop,
          packetLossPct: this.latestPacketLossPct,
          jitterMs: this.latestJitterMs,
          autoAdapted: decision.autoAdapted,
          effectiveQualityLabel: decision.effectiveLabel,
          remoteMouseDisabled: Boolean(msg.remote_mouse_disabled),
          remoteKeyboardDisabled: Boolean(msg.remote_keyboard_disabled),
          activeClients:
            typeof msg.active_clients === "number" && msg.active_clients >= 1
              ? msg.active_clients
              : 1,
          role: nextRole,
          permissions: nextPerms,
          controllerName: nextCtrlName,
          inputPaused: nextPaused,
          qualityTier,
          gamepadVigemAvailable: Boolean(msg.gamepad_vigem_available),
          remoteCursorVisible:
            typeof msg.cursor_visible === "boolean"
              ? msg.cursor_visible
              : this.hud.remoteCursorVisible ?? null,
        };
        this.callbacks.onHudUpdate({ ...this.hud });
      } else if (msg.type === "cursor_state") {
        if (this.hud.remoteCursorVisible !== msg.visible) {
          this.hud = {
            ...this.hud,
            remoteCursorVisible: msg.visible,
          };
          this.callbacks.onHudUpdate({ ...this.hud });
        }
      } else if (msg.type === "gamepad_rumble") {
        this.callbacks.onGamepadRumble?.(
          msg.pad_index ?? 0,
          msg.large_motor ?? 0,
          msg.small_motor ?? 0
        );
      } else if (msg.type === "clipboard_sync") {
        // PRIV-01: Never touch local clipboard unless user explicitly enabled auto-sync for this session.
        if (!this.clipboardAutoSync || !this.hud.permissions.clipboard) return;
        this.lastRemoteClip = msg.text;
        this.lastSentClip = msg.text;
        this.callbacks.onRemoteClipboard(msg.text);
        navigator.clipboard?.writeText(msg.text).catch(() => {});
      } else if (msg.type === "clipboard_once") {
        // PRIV-01: Write only when triggered by explicit user "读取一次" action.
        if (!this.pendingClipboardRead) return;
        this.pendingClipboardRead = false;
        this.lastRemoteClip = msg.text;
        navigator.clipboard?.writeText(msg.text).catch(() => {});
        this.callbacks.onClipboardOnce?.(msg.text);
      }
    } catch {
      // Ignore malformed JSON
    }
  }

  private startTelemetryLoop(): void {
    if (this.statsTimer !== null) {
      window.clearInterval(this.statsTimer);
    }
    this.prevPacketsLost = 0;
    this.prevPacketsRecv = 0;
    this.prevJbDelay = 0;
    this.prevJbEmitted = 0;

    this.statsTimer = window.setInterval(() => {
      if (this.closed) return;
      this.pingSeq += 1;
      this.sendControl({
        type: "stats_ping",
        seq: this.pingSeq,
        client_ts_ms: Date.now(),
      });
      void this.inspectActiveRoute();
    }, 500);
  }

  private async inspectActiveRoute(): Promise<void> {
    if (!this.pc) return;
    try {
      const stats = await this.pc.getStats();
      const candidates = new Map<string, string>();
      let selectedPair: {
        localId?: string;
        remoteId?: string;
        rttSec?: number;
      } | null = null;

      stats.forEach((report) => {
        if (
          report.type === "local-candidate" ||
          report.type === "remote-candidate"
        ) {
          candidates.set(report.id, String(report.candidateType ?? ""));
        } else if (
          report.type === "candidate-pair" &&
          (report.state === "succeeded" || report.nominated)
        ) {
          selectedPair = {
            localId: report.localCandidateId,
            remoteId: report.remoteCandidateId,
            rttSec:
              typeof report.currentRoundTripTime === "number"
                ? report.currentRoundTripTime
                : undefined,
          };
        } else if (report.type === "inbound-rtp" && report.kind === "video") {
          if (typeof report.framesPerSecond === "number") {
            this.clientVideoFps = report.framesPerSecond;
          }
          if (typeof report.jitter === "number") {
            this.latestJitterMs = Math.round(report.jitter * 1000);
          }
          const lost =
            typeof report.packetsLost === "number" ? report.packetsLost : 0;
          const recv =
            typeof report.packetsReceived === "number"
              ? report.packetsReceived
              : 0;
          if (this.prevPacketsRecv > 0 && recv >= this.prevPacketsRecv) {
            const dLost = Math.max(0, lost - this.prevPacketsLost);
            const dRecv = Math.max(0, recv - this.prevPacketsRecv);
            const dTot = dLost + dRecv;
            this.latestPacketLossPct =
              dTot > 0 ? Number(((dLost / dTot) * 100).toFixed(1)) : 0;
          }
          this.prevPacketsLost = lost;
          this.prevPacketsRecv = recv;

          const jbDelay =
            typeof report.jitterBufferDelay === "number"
              ? report.jitterBufferDelay
              : 0;
          const jbEmit =
            typeof report.jitterBufferEmittedCount === "number"
              ? report.jitterBufferEmittedCount
              : 0;
          if (this.prevJbEmitted > 0 && jbEmit > this.prevJbEmitted) {
            const avgJbSec =
              (jbDelay - this.prevJbDelay) / (jbEmit - this.prevJbEmitted);
            this.latestJitterBufferMs = Math.max(0, Math.round(avgJbSec * 1000));
          }
          this.prevJbDelay = jbDelay;
          this.prevJbEmitted = jbEmit;
        }
      });

      if (selectedPair) {
        const pair = selectedPair as {
          localId?: string;
          remoteId?: string;
          rttSec?: number;
        };
        if (typeof pair.rttSec === "number" && pair.rttSec > 0) {
          this.webrtcRttMs = Math.max(1, Math.round(pair.rttSec * 1000));
        }
        const localType = pair.localId ? candidates.get(pair.localId) : "";
        const remoteType = pair.remoteId ? candidates.get(pair.remoteId) : "";
        const isRelay = localType === "relay" || remoteType === "relay";
        this.isRelayRoute = isRelay;
        this.hud = {
          ...this.hud,
          connectionType: isRelay ? "服务器中继" : "P2P直连",
        };
      }
    } catch {
      // Ignore stats errors on older webviews
    }
  }
}
