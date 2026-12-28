import type { HudStats } from "../types/protocol";
import {
  QUALITY_TIER_META,
  explainConnectionRoute,
  type ConnectionQualityTier,
} from "./connectionQuality";
import type { SessionPhase } from "./webrtcSession";

export type ErrorActionKind =
  | "retry"
  | "edit_preset"
  | "open_security"
  | "paste_invite"
  | "none";

export interface UserErrorGuide {
  title: string;
  summary: string;
  nextActionLabel: string;
  nextActionKind: ErrorActionKind;
  retryable: boolean;
  technicalDetail: string;
}

export interface DiagnosticCheckItem {
  id: string;
  label: string;
  status: "ok" | "warn" | "error";
  detail: string;
  actionHint: string;
}

export interface DiagnosticContext {
  platform: string;
  appVersion: string;
  phase: SessionPhase;
  deviceId: string;
  serverHost: string;
  authMode: "password" | "invite" | "trusted_device";
  errorGuide?: UserErrorGuide | null;
  hud?: HudStats | null;
  qualityTier?: ConnectionQualityTier;
}

const TERMINAL_REASONS = new Set([
  "host_rejected",
  "host_kicked",
  "host_stopped_all",
  "host_emergency_hotkey",
  "approval_timeout",
  "invalid_password",
  "invalid_token",
  "invalid_server_token",
  "invite_invalid",
  "invite_expired",
  "trust_revoked",
  "resume_expired",
  "resume_revoked",
  "auth_failed",
  "host_offline",
  "device_offline",
  "device_not_found",
  "max_clients_reached",
  "replaced_by_new_client",
  "user_disconnect",
  "client_closed",
  "unmount",
]);

/**
 * Strips any potential password/token/invite secret substrings before displaying
 * or copying technical error details / diagnostics (RL-03 & INFO-02).
 */
export function sanitizeTechnicalDetail(raw: string): string {
  return raw
    .replace(
      /(password|server_token|invite_token|trust_token|resume_token|token|secret)\s*[:=]\s*[^\s,;}"'&]+/gi,
      "$1=***"
    )
    .replace(/(inv_[a-zA-Z0-9]+|td_[a-zA-Z0-9]+|res_[a-zA-Z0-9]+)\.[a-zA-Z0-9]+/g, "$1.***")
    .trim();
}

export function isTerminalDisconnectReason(rawReason: string): boolean {
  const norm = rawReason.trim().toLowerCase();
  if (!norm) return false;
  if (TERMINAL_REASONS.has(norm)) return true;
  if (
    norm.includes("host_rejected") ||
    norm.includes("host_kicked") ||
    norm.includes("host_stopped_all") ||
    norm.includes("host_emergency_hotkey") ||
    norm.includes("approval_timeout") ||
    norm.includes("invite_invalid") ||
    norm.includes("invite_expired") ||
    norm.includes("trust_revoked") ||
    norm.includes("resume_expired") ||
    norm.includes("resume_revoked") ||
    norm.includes("invalid_password") ||
    norm.includes("wrong password") ||
    (norm.includes("password") && norm.includes("invalid")) ||
    norm.includes("invalid_token") ||
    norm.includes("invalid_server_token") ||
    norm.includes("server_token") ||
    norm.includes("max_clients_reached") ||
    norm.includes("replaced_by_new_client") ||
    norm.includes("host_offline") ||
    norm.includes("not online") ||
    norm.includes("not found") ||
    norm.includes("fingerprint") ||
    norm.includes("certificate") ||
    (norm.includes("tls") && norm.includes("verify"))
  ) {
    return true;
  }
  return false;
}

/**
 * Translates raw protocol/WebRTC/TLS errors into calm, understandable Chinese guidance
 * with a clear cause and 1 actionable next step (RL-03).
 */
export function explainConnectionError(rawReason: string): UserErrorGuide {
  const technicalDetail = sanitizeTechnicalDetail(rawReason || "unknown");
  const norm = technicalDetail.toLowerCase();

  if (norm.includes("resume_expired")) {
    return {
      title: "原会话自动恢复窗口已过期",
      summary:
        "连接中断时间已超过被控端允许的自动恢复窗口，原会话已自动结束。如需继续请重新发起连接并等待对方确认。",
      nextActionLabel: "重新请求连接",
      nextActionKind: "retry",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("resume_revoked")) {
    return {
      title: "原会话恢复凭据已失效",
      summary:
        "对方电脑已主动停止连接、收紧权限或撤销了本次授权，原会话不能自动恢复。如需继续请重新发起连接并等待对方确认。",
      nextActionLabel: "重新请求连接",
      nextActionKind: "retry",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("invite_expired")) {
    return {
      title: "该临时邀请已过期",
      summary: "临时邀请已超过有效期，请联系被控电脑端重新生成新的邀请链接或二维码。",
      nextActionLabel: "粘贴新邀请",
      nextActionKind: "paste_invite",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("invite_invalid")) {
    return {
      title: "临时邀请已失效或已被使用",
      summary: "该邀请可能已超过使用次数（单次邀请）、已被对方撤销或复制不完整。",
      nextActionLabel: "粘贴新邀请",
      nextActionKind: "paste_invite",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("trust_revoked")) {
    return {
      title: "本机的可信设备授权已被撤销",
      summary: "对方电脑已将本机从可信设备列表中移除，无法再凭旧信任直接连接。",
      nextActionLabel: "粘贴新邀请或输入密码",
      nextActionKind: "edit_preset",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("host_rejected")) {
    return {
      title: "对方拒绝了本次连接请求",
      summary: "被控电脑端已拒绝此次接入，未传输任何画面或控制权限。",
      nextActionLabel: "重新发起请求",
      nextActionKind: "retry",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("approval_timeout")) {
    return {
      title: "等待对方确认超时",
      summary: "对方电脑在有效等待时间内未确认连接授权，请求已自动关闭。",
      nextActionLabel: "重新发送连接请求",
      nextActionKind: "retry",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("host_emergency_hotkey")) {
    return {
      title: "对方已紧急停止全部远程连接",
      summary: "被控电脑端通过紧急停止快捷键结束了所有远程会话。",
      nextActionLabel: "返回主页",
      nextActionKind: "none",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("host_kicked") || norm.includes("host_stopped_all")) {
    return {
      title: "对方已主动结束本次远程连接",
      summary: "被控电脑端已断开此会话，如需继续协助请重新发起连接。",
      nextActionLabel: "重新连接",
      nextActionKind: "retry",
      retryable: false,
      technicalDetail,
    };
  }

  if (
    norm.includes("invalid_password") ||
    norm.includes("auth_failed") ||
    norm.includes("密码错误") ||
    (norm.includes("password") &&
      (norm.includes("wrong") ||
        norm.includes("invalid") ||
        norm.includes("mismatch")))
  ) {
    return {
      title: "访问密码不正确",
      summary: "请核对被控电脑上的当前访问密码，确认区分大小写后重试。",
      nextActionLabel: "修改密码",
      nextActionKind: "edit_preset",
      retryable: false,
      technicalDetail,
    };
  }

  if (
    norm.includes("host_offline") ||
    norm.includes("device_offline") ||
    norm.includes("device_not_found") ||
    norm.includes("not online") ||
    norm.includes("offline")
  ) {
    return {
      title: "目标电脑当前不在线",
      summary: "请确认对方电脑已开机、网络正常，且已开启「这台电脑（允许共享）」或系统服务。",
      nextActionLabel: "重试连接",
      nextActionKind: "retry",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("max_clients_reached")) {
    return {
      title: "被控电脑已达同时连接上限",
      summary: "当前连接的设备数量已达到被控端设置的上限，请先断开其他设备或在被控端调高上限。",
      nextActionLabel: "稍后重试",
      nextActionKind: "retry",
      retryable: false,
      technicalDetail,
    };
  }

  if (norm.includes("replaced_by_new_client")) {
    return {
      title: "连接已被其他设备接管",
      summary: "被控电脑当前仅允许单台设备连接，新设备接入后已结束本次会话。",
      nextActionLabel: "重新连接",
      nextActionKind: "retry",
      retryable: false,
      technicalDetail,
    };
  }

  if (
    norm.includes("invalid_token") ||
    norm.includes("invalid_server_token") ||
    norm.includes("server_token") ||
    norm.includes("unauthorized")
  ) {
    return {
      title: "服务器校验密钥不匹配",
      summary: "当前配置的私有服务器 Token 与信令服务器不一致，请在高级安全设置中核对。",
      nextActionLabel: "打开安全设置",
      nextActionKind: "open_security",
      retryable: false,
      technicalDetail,
    };
  }

  if (
    norm.includes("fingerprint") ||
    norm.includes("certificate") ||
    norm.includes("cert") ||
    norm.includes("tls") ||
    norm.includes("ssl")
  ) {
    return {
      title: "服务器安全证书校验未通过",
      summary: "当前服务器 TLS 证书指纹与本地记录不一致，请确认是否更换过服务器证书。",
      nextActionLabel: "检查安全指纹",
      nextActionKind: "open_security",
      retryable: false,
      technicalDetail,
    };
  }

  if (
    norm.includes("webrtc") ||
    norm.includes("ice") ||
    norm.includes("disconnected") ||
    norm.includes("failed")
  ) {
    return {
      title: "画面通道暂时中断",
      summary: "可能是当前网络波动或跨网路径临时中断，重新连接将重新协商直连或中继通道。",
      nextActionLabel: "立即重连",
      nextActionKind: "retry",
      retryable: true,
      technicalDetail,
    };
  }

  if (
    norm.includes("signaling") ||
    norm.includes("websocket") ||
    norm.includes("timeout") ||
    norm.includes("refused") ||
    norm.includes("closed") ||
    norm.includes("network")
  ) {
    return {
      title: "无法连接云端信令服务器",
      summary: "请检查本机网络与代理设置，确认信令服务器地址可达后重试。",
      nextActionLabel: "重试连接",
      nextActionKind: "retry",
      retryable: true,
      technicalDetail,
    };
  }

  return {
    title: "连接未能完成",
    summary: "可能是网络临时波动或对方端状态变化导致，请检查网络与目标电脑状态后重试。",
    nextActionLabel: "重试连接",
    nextActionKind: "retry",
    retryable: true,
    technicalDetail,
  };
}

/**
 * Generates stage-specific diagnostic check items (INFO-02 #1 & #2).
 */
export function buildDiagnosticChecks(ctx: DiagnosticContext): DiagnosticCheckItem[] {
  const items: DiagnosticCheckItem[] = [];
  const errRaw = (ctx.errorGuide?.technicalDetail ?? "").toLowerCase();

  if (ctx.phase === "connected" && ctx.hud) {
    const tier = ctx.qualityTier ?? "measuring";
    const meta = QUALITY_TIER_META[tier];
    const route = explainConnectionRoute(ctx.hud.connectionType);

    items.push({
      id: "route",
      label: `传输路径：${route.title}`,
      status: ctx.hud.connectionType === "探测中" ? "warn" : "ok",
      detail: route.detail,
      actionHint:
        ctx.hud.connectionType === "服务器中继"
          ? "如双方在同一局域网却走中继，可检查路由器 UPnP 或电脑防火墙是否放行 UDP。"
          : "当前路径运行正常，无需调整。",
    });

    items.push({
      id: "latency",
      label: `当前连接体验：${meta.label}（实测 ${ctx.hud.rttMs}ms）`,
      status: tier === "poor" ? "error" : tier === "fair" ? "warn" : "ok",
      detail: `当前实测往返延迟 ${ctx.hud.rttMs}ms，抖动 ${ctx.hud.jitterMs}ms，丢包 ${ctx.hud.packetLossPct}%（均为当前测量值）。`,
      actionHint:
        tier === "poor"
          ? "建议在工具面板中将画质切换为「流畅」或「标清」，并开启「优先保持低延迟」。"
          : tier === "fair"
            ? "如感觉操作略有延迟，可适当降低目标帧率至 30 帧。"
            : "当前延迟表现良好。",
    });

    items.push({
      id: "encode",
      label: `编码与画面：${ctx.hud.encoderName || "检测中"} (${ctx.hud.width}×${ctx.hud.height})`,
      status: ctx.hud.encodeMs > 25 ? "warn" : "ok",
      detail: `被控端单帧编码实测 ${ctx.hud.encodeMs.toFixed(1)}ms，当前输出 ${Math.round(ctx.hud.fps)} fps。`,
      actionHint:
        ctx.hud.encodeMs > 25
          ? "被控端编码耗时偏高，可尝试降低画质档位减轻显卡/CPU 负载。"
          : "被控端硬件编码运行顺畅。",
    });

    items.push({
      id: "permissions",
      label: `当前角色与权限：${ctx.hud.role === "controller" ? "控制者" : "仅查看"}`,
      status: ctx.hud.inputPaused || ctx.hud.role === "viewer" ? "warn" : "ok",
      detail: ctx.hud.inputPaused
        ? "被控端已主动暂停远程输入，画面保持正常。"
        : ctx.hud.role === "viewer"
          ? "当前仅允许查看画面，不可发送鼠标或键盘输入。"
          : `已授权：${[
              ctx.hud.permissions.mouse ? "鼠标" : "",
              ctx.hud.permissions.keyboard ? "键盘" : "",
              ctx.hud.permissions.clipboard ? "剪贴板" : "",
              ctx.hud.permissions.audio ? "声音" : "",
              ctx.hud.permissions.admin ? "管理员" : "",
            ]
              .filter(Boolean)
              .join(" / ")}`,
      actionHint:
        ctx.hud.role === "viewer"
          ? "如需操作对方电脑，可点击顶部栏「申请控制权」。"
          : ctx.hud.inputPaused
            ? "需由被控电脑端点击「恢复输入」。"
            : "权限状态正常。",
    });
    return items;
  }

  // Error / Pre-connect stage diagnostics tailored to failure point
  const isNetworkErr =
    errRaw.includes("signaling") ||
    errRaw.includes("websocket") ||
    errRaw.includes("timeout") ||
    errRaw.includes("refused") ||
    errRaw.includes("tls") ||
    errRaw.includes("cert") ||
    errRaw.includes("fingerprint");

  items.push({
    id: "signaling",
    label: `信令服务器可达性（${ctx.serverHost || "未配置"}）`,
    status: isNetworkErr ? "error" : "ok",
    detail: isNetworkErr
      ? "连接信令服务或校验 TLS 安全证书时中断。"
      : "已能与云端信令服务通信。",
    actionHint: isNetworkErr
      ? "检查本机网络与代理，并在「高级安全设置」核对服务器地址与证书指纹。"
      : "信令通道正常。",
  });

  const isAuthErr =
    errRaw.includes("password") ||
    errRaw.includes("invite") ||
    errRaw.includes("trust") ||
    errRaw.includes("token");
  if (isAuthErr) {
    items.push({
      id: "auth",
      label:
        ctx.authMode === "invite"
          ? "临时邀请凭据校验"
          : ctx.authMode === "trusted_device"
            ? "可信设备凭据校验"
            : "访问密码校验",
      status: "error",
      detail: ctx.errorGuide?.summary || "身份凭据未通过验证。",
      actionHint:
        ctx.authMode === "invite"
          ? "请联系对方在「这台电脑」页面重新生成新的临时邀请。"
          : "请在电脑配置中核对密码，或改用对方新发送的临时邀请。",
    });
  }

  const isHostStateErr =
    errRaw.includes("offline") ||
    errRaw.includes("rejected") ||
    errRaw.includes("approval_timeout") ||
    errRaw.includes("max_clients");
  if (isHostStateErr) {
    items.push({
      id: "host_state",
      label: `目标电脑状态（${ctx.deviceId || "未指定"}）`,
      status: "error",
      detail: ctx.errorGuide?.summary || "目标电脑当前不可接入。",
      actionHint:
        errRaw.includes("offline")
          ? "确认目标电脑已开启 LiteDesk 的「允许控制本机」并处于在线就绪状态。"
          : "通知对方电脑在弹出请求卡片中点击「允许控制」或「仅查看」。",
    });
  }

  const isWebrtcErr = errRaw.includes("webrtc") || errRaw.includes("ice");
  if (isWebrtcErr) {
    items.push({
      id: "ice",
      label: "媒体通道协商（P2P / TURN 中继）",
      status: "error",
      detail: "信令认证已通过，但双方未能完成 WebRTC 媒体传输通道建立或链路中断。",
      actionHint: "检查企业防火墙/校园网是否拦截 UDP，并确认云服务器 TURN 端口（3478）可达。",
    });
  }

  return items;
}

/**
 * Generates a strictly sanitized plain-text diagnostic report safe to copy and share (INFO-02 #3).
 * Never includes passwords, server tokens, invite secrets, trust tokens, or clipboard contents.
 */
export function buildSanitizedDiagnosticReport(ctx: DiagnosticContext): string {
  const lines: string[] = [
    "=== LiteDesk 脱敏诊断报告 ===",
    `生成时间: ${new Date().toISOString()}`,
    `客户端平台: ${ctx.platform} | 版本: ${ctx.appVersion || "unknown"}`,
    `连接阶段: ${ctx.phase} | 认证方式: ${ctx.authMode}`,
    `目标设备 ID: ${ctx.deviceId || "未填写"}`,
    `信令服务器主机: ${ctx.serverHost || "未配置"}`,
  ];

  if (ctx.hud && ctx.phase === "connected") {
    const tier = ctx.qualityTier ?? "measuring";
    lines.push(
      `连接体验分层: ${QUALITY_TIER_META[tier].label}`,
      `传输路径: ${ctx.hud.connectionType}`,
      `实测指标: RTT=${ctx.hud.rttMs}ms | 抖动=${ctx.hud.jitterMs}ms | 丢包=${ctx.hud.packetLossPct}% | FPS=${Math.round(ctx.hud.fps)} | 码率=${ctx.hud.bitrateKbps}kbps`,
      `编码信息: ${ctx.hud.encoderName || "N/A"} | 分辨率=${ctx.hud.width}x${ctx.hud.height} | 编码耗时=${ctx.hud.encodeMs.toFixed(1)}ms`,
      `角色与安全: role=${ctx.hud.role} | inputPaused=${ctx.hud.inputPaused} | secureDesktop=${ctx.hud.isSecureDesktop} | activeClients=${ctx.hud.activeClients}`
    );
  }

  if (ctx.errorGuide) {
    lines.push(
      `错误摘要: ${ctx.errorGuide.title}`,
      `技术原因(已脱敏): ${sanitizeTechnicalDetail(ctx.errorGuide.technicalDetail)}`
    );
  }

  const checks = buildDiagnosticChecks(ctx);
  lines.push("--- 分阶段检查 ---");
  for (const c of checks) {
    lines.push(`[${c.status.toUpperCase()}] ${c.label} -> ${c.actionHint}`);
  }
  lines.push("(注：已自动脱敏，不包含密码、Token、邀请密钥或剪贴板正文)");
  return lines.join("\n");
}
