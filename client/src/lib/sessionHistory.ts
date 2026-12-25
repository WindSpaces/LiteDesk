import type { SessionPermissions, SessionRole } from "../types/protocol";

const CLIENT_HISTORY_STORAGE_KEY = "litedesk_client_session_history_v1";
const MAX_CLIENT_HISTORY = 50;

/**
 * Local session metadata record (HIST-01).
 * Strictly metadata-only: NEVER stores screenshots, audio, clipboard text, file contents, or passwords.
 */
export interface ClientSessionHistoryEntry {
  id: string;
  peerName: string;
  peerDeviceId: string;
  authMethod: "password" | "invite" | "trusted_device";
  role: SessionRole;
  permissions: SessionPermissions;
  startedAtMs: number;
  endedAtMs: number;
  durationSecs: number;
  outcome:
    | "ended_by_client"
    | "ended_by_host"
    | "rejected"
    | "approval_timeout"
    | "trust_revoked"
    | "network_lost"
    | "failed";
  failureReason?: string | null;
}

function sanitizeShortReason(raw?: string | null): string | null {
  if (!raw) return null;
  // Strip any accidental query strings, secrets, or overly long stack traces
  const clean = raw
    .replace(/litedesk:\/\/\S+/gi, "[已脱敏链接]")
    .replace(/(token|password|secret)\s*[:=]\s*\S+/gi, "$1=[已脱敏]")
    .trim();
  if (!clean) return null;
  return clean.length > 120 ? `${clean.slice(0, 120)}…` : clean;
}

export function loadClientSessionHistory(): ClientSessionHistoryEntry[] {
  try {
    const raw = localStorage.getItem(CLIENT_HISTORY_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

export function recordClientSessionHistory(
  entry: Omit<ClientSessionHistoryEntry, "id">
): ClientSessionHistoryEntry[] {
  const list = loadClientSessionHistory();
  const next: ClientSessionHistoryEntry = {
    ...entry,
    id: `ch_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`,
    failureReason: sanitizeShortReason(entry.failureReason),
  };
  const merged = [next, ...list].slice(0, MAX_CLIENT_HISTORY);
  try {
    localStorage.setItem(CLIENT_HISTORY_STORAGE_KEY, JSON.stringify(merged));
  } catch {
    // Ignore storage quota issues
  }
  return merged;
}

export function clearClientSessionHistory(): ClientSessionHistoryEntry[] {
  try {
    localStorage.removeItem(CLIENT_HISTORY_STORAGE_KEY);
  } catch {
    // Ignore
  }
  return [];
}

export function classifyClientOutcome(
  reason: string
): ClientSessionHistoryEntry["outcome"] {
  const low = reason.toLowerCase();
  if (!low || low === "client_closed" || low === "user_disconnected") {
    return "ended_by_client";
  }
  if (low.includes("host_rejected") || low.includes("rejected")) {
    return "rejected";
  }
  if (low.includes("approval_timeout")) {
    return "approval_timeout";
  }
  if (low.includes("trust_revoked")) {
    return "trust_revoked";
  }
  if (
    low.includes("host_kicked") ||
    low.includes("host_stopped") ||
    low.includes("host_emergency") ||
    low.includes("replaced_by_new_client")
  ) {
    return "ended_by_host";
  }
  if (
    low.includes("ice") ||
    low.includes("signaling_closed") ||
    low.includes("network") ||
    low.includes("timeout")
  ) {
    return "network_lost";
  }
  return "failed";
}

export function formatHistoryOutcome(outcome: string): {
  label: string;
  tone: "ok" | "muted" | "warn" | "danger";
} {
  switch (outcome) {
    case "ended_by_client":
      return { label: "正常断开", tone: "ok" };
    case "ended_by_host":
      return { label: "被控端结束", tone: "muted" };
    case "rejected":
      return { label: "被拒绝", tone: "danger" };
    case "approval_timeout":
      return { label: "确认超时", tone: "warn" };
    case "trust_revoked":
      return { label: "信任已移除", tone: "danger" };
    case "network_lost":
      return { label: "网络中断", tone: "warn" };
    default:
      return { label: "连接失败", tone: "danger" };
  }
}

export function formatHistoryAuthMethod(method: string): string {
  switch (method) {
    case "invite":
      return "临时邀请";
    case "trusted_device":
      return "可信设备";
    default:
      return "访问密码";
  }
}

export function formatHistoryDuration(secs: number): string {
  if (!Number.isFinite(secs) || secs <= 0) return "<1秒";
  if (secs < 60) return `${secs}秒`;
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  if (m < 60) return s > 0 ? `${m}分${s}秒` : `${m}分钟`;
  const h = Math.floor(m / 60);
  const rm = m % 60;
  return rm > 0 ? `${h}小时${rm}分` : `${h}小时`;
}

export function formatHistoryTime(tsMs: number): string {
  if (!tsMs) return "";
  const d = new Date(tsMs);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getMonth() + 1}/${d.getDate()} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function formatHistoryPermissions(p: SessionPermissions): string {
  const list: string[] = [];
  if (p.mouse) list.push("鼠标");
  if (p.keyboard) list.push("键盘");
  if (p.clipboard) list.push("剪贴板");
  if (p.audio) list.push("声音");
  if (p.fileTransfer) list.push("文件");
  if (p.admin) list.push("管理员");
  return list.length > 0 ? list.join(" / ") : "仅观看画面";
}
