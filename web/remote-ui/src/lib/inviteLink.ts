import {
  STANDARD_CONTROL_PERMISSIONS,
  VIEW_ONLY_PERMISSIONS,
  type SessionPermissions,
  type SessionRole,
} from "../types/protocol";

export const INVITE_LINK_VERSION = 1;

export interface InviteLinkParams {
  serverUrl: string;
  deviceId: string;
  inviteToken: string;
  hostName?: string;
  role: SessionRole;
  permissions?: SessionPermissions;
  expiresAtMs?: number;
  certFingerprint?: string;
  serverToken?: string;
}

export interface ParsedInviteLink {
  version: number;
  serverUrl: string;
  deviceId: string;
  inviteToken: string;
  hostName: string;
  role: SessionRole;
  permissions: SessionPermissions;
  expiresAtMs?: number;
  certFingerprint: string;
  serverToken: string;
}

export type InviteValidationResult =
  | { ok: true; invite: ParsedInviteLink }
  | { ok: false; title: string; detail: string };

export function encodeInvitePermMask(
  role: SessionRole,
  perms?: SessionPermissions
): string {
  const p =
    perms ??
    (role === "viewer"
      ? VIEW_ONLY_PERMISSIONS
      : STANDARD_CONTROL_PERMISSIONS);
  let code = "v";
  if (role === "controller") {
    if (p.mouse) code += "m";
    if (p.keyboard) code += "k";
  }
  if (p.clipboard) code += "c";
  if (p.audio) code += "a";
  if (p.fileTransfer) code += "f";
  if (role === "controller" && p.admin) code += "x";
  return code;
}

export function decodeInvitePermMask(
  role: SessionRole,
  mask: string | null | undefined
): SessionPermissions {
  if (!mask || !mask.trim()) {
    return role === "viewer"
      ? { ...VIEW_ONLY_PERMISSIONS }
      : { ...STANDARD_CONTROL_PERMISSIONS };
  }
  const m = mask.trim().toLowerCase();
  const isViewer = role === "viewer";
  return {
    view: true,
    mouse: !isViewer && m.includes("m"),
    keyboard: !isViewer && m.includes("k"),
    clipboard: m.includes("c"),
    audio: m.includes("a"),
    fileTransfer: m.includes("f"),
    admin: !isViewer && m.includes("x"),
  };
}

/**
 * Builds a shareable temporary invite URI (`litedesk://invite?...`).
 * PRIV-03/04: NEVER includes any long-term host password.
 * LINK-01 #4/#5: Includes link format version `v=1`, requested permissions `p`, and expiry `exp`.
 */
export function buildInviteLink(p: InviteLinkParams): string {
  const qs = new URLSearchParams();
  qs.set("v", String(INVITE_LINK_VERSION));
  qs.set("d", p.deviceId.trim());
  qs.set("i", p.inviteToken.trim());
  qs.set("s", p.serverUrl.trim());
  qs.set("r", p.role);
  qs.set("p", encodeInvitePermMask(p.role, p.permissions));
  if (p.expiresAtMs && p.expiresAtMs > 0) {
    qs.set("exp", String(Math.floor(p.expiresAtMs)));
  }
  if (p.hostName?.trim()) qs.set("n", p.hostName.trim());
  if (p.certFingerprint?.trim()) qs.set("fp", p.certFingerprint.trim());
  if (p.serverToken?.trim()) qs.set("st", p.serverToken.trim());
  return `litedesk://invite?${qs.toString()}`;
}

const INVITE_URI_RE =
  /(?:litedesk:\/\/invite|https:\/\/[^\s/]+(?:\/litedesk)?\/invite)\?[^\s<>'"\u3000-\u303f\uff00-\uffef]+/i;
const APPROVAL_URI_RE = /litedesk:\/\/approval\?[^\s<>'"\u3000-\u303f\uff00-\uffef]+/i;
const DEVICE_ID_RE = /^[a-zA-Z0-9_-]{3,48}$/;
const INVITE_TOKEN_RE = /^inv_[a-zA-Z0-9]+\.[a-zA-Z0-9]{8,}$/;

export function parseApprovalDeepLink(
  raw: string | null | undefined
): { sessionId: string } | null {
  const text = (raw ?? "").trim();
  const match = text.match(APPROVAL_URI_RE);
  if (!match) return null;
  try {
    const qIdx = match[0].indexOf("?");
    if (qIdx < 0) return null;
    const qs = new URLSearchParams(match[0].slice(qIdx + 1));
    const sid = (qs.get("sid") ?? "").trim();
    return sid ? { sessionId: sid } : null;
  } catch {
    return null;
  }
}

/**
 * LINK-01 #4: Strictly validates an invite URI (custom `litedesk://invite` or HTTPS App Link)
 * before presenting the confirmation dialog. Returns actionable Chinese reasons on failure.
 */
export function validateInviteText(
  raw: string | null | undefined,
  nowMs: number = Date.now()
): InviteValidationResult {
  const text = (raw ?? "").trim();
  if (!text) {
    return {
      ok: false,
      title: "未检测到邀请链接",
      detail: "请扫码或粘贴完整的 litedesk://invite?... 或 https://.../invite?... 链接。",
    };
  }
  const match = text.match(INVITE_URI_RE);
  if (!match) {
    return {
      ok: false,
      title: "邀请链接格式无效",
      detail: "链接应以 litedesk://invite? 或受支持的 HTTPS 邀请地址开头，请确认复制完整。",
    };
  }

  try {
    const queryIdx = match[0].indexOf("?");
    if (queryIdx < 0) {
      return {
        ok: false,
        title: "邀请链接缺少参数",
        detail: "未找到有效的设备 ID 与邀请码参数，请联系对方重新生成。",
      };
    }
    const qs = new URLSearchParams(match[0].slice(queryIdx + 1));

    const rawVer = (qs.get("v") ?? "1").trim();
    const parsedVer = Number(rawVer);
    if (!Number.isInteger(parsedVer) || parsedVer < 1) {
      return {
        ok: false,
        title: "邀请链接版本格式无效",
        detail: `无法识别的版本标识 (v=${rawVer})，请联系对方重新生成邀请。`,
      };
    }
    if (parsedVer > INVITE_LINK_VERSION) {
      return {
        ok: false,
        title: "邀请链接版本过新",
        detail: `该邀请使用协议 v${parsedVer}，当前客户端最高支持 v${INVITE_LINK_VERSION}，请先检查更新升级 LiteDesk。`,
      };
    }

    const deviceId = (qs.get("d") ?? "").trim();
    if (!deviceId || !DEVICE_ID_RE.test(deviceId)) {
      return {
        ok: false,
        title: "目标设备 ID 格式异常",
        detail: "邀请中的目标设备 ID 缺失或包含非法字符，已拒绝打开以保障安全。",
      };
    }

    const inviteToken = (qs.get("i") ?? "").trim();
    if (!inviteToken || !INVITE_TOKEN_RE.test(inviteToken)) {
      return {
        ok: false,
        title: "临时邀请码格式不正确",
        detail: "邀请码可能被截断或已被篡改，请让对方重新复制完整链接。",
      };
    }

    const serverUrl = (qs.get("s") ?? "").trim();
    if (serverUrl) {
      const lowSrv = serverUrl.toLowerCase();
      if (!lowSrv.startsWith("wss://") && !lowSrv.startsWith("ws://")) {
        return {
          ok: false,
          title: "服务器地址协议不受支持",
          detail: "信令服务器地址必须使用 wss:// 或 ws:// 协议，已拒绝自动连接。",
        };
      }
      try {
        const parsedSrv = new URL(serverUrl);
        if (!parsedSrv.hostname) {
          throw new Error("missing host");
        }
      } catch {
        return {
          ok: false,
          title: "服务器地址格式无效",
          detail: "无法解析邀请中的信令服务器地址，请核对后重新生成。",
        };
      }
    }

    const rawExp = (qs.get("exp") ?? "").trim();
    let expiresAtMs: number | undefined = undefined;
    if (rawExp) {
      const expNum = Number(rawExp);
      if (Number.isFinite(expNum) && expNum > 0) {
        expiresAtMs = expNum;
        if (nowMs > expNum) {
          return {
            ok: false,
            title: "该临时邀请已超过有效期",
            detail: "邀请链接已过期失效，请联系被控电脑端重新生成新的临时邀请。",
          };
        }
      }
    }

    const rawRole = (qs.get("r") ?? "controller").trim().toLowerCase();
    const role: SessionRole = rawRole === "viewer" ? "viewer" : "controller";
    const permissions = decodeInvitePermMask(role, qs.get("p"));

    return {
      ok: true,
      invite: {
        version: parsedVer,
        deviceId,
        inviteToken,
        serverUrl,
        hostName: (qs.get("n") ?? deviceId).trim() || deviceId,
        role,
        permissions,
        expiresAtMs,
        certFingerprint: (qs.get("fp") ?? "").trim(),
        serverToken: (qs.get("st") ?? "").trim(),
      },
    };
  } catch {
    return {
      ok: false,
      title: "邀请链接解析失败",
      detail: "链接包含无法解析的字符，请重新扫码或粘贴完整链接。",
    };
  }
}

/**
 * Parses a pasted `litedesk://invite?...` or HTTPS invite URI (returns null on invalid).
 */
export function parseInviteText(
  raw: string | null | undefined
): ParsedInviteLink | null {
  const res = validateInviteText(raw);
  return res.ok ? res.invite : null;
}
