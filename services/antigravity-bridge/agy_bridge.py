#!/usr/bin/env python3
"""
Antigravity Mobile Desktop Bridge (agy-bridge)
Bridges the native Android Antigravity Mobile app to:
  1. Official Antigravity CLI (agy.exe) using bidirectional stream-json NDJSON over HTTP+SSE.
  2. Local Antigravity Desktop conversations (transcript.jsonl) for instant native viewing.

Zero third-party web framework dependencies (Python 3.8+ stdlib ThreadingHTTPServer).
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import io
import json
import os
import queue
import random
import re
import secrets
import shutil
import socket
import ssl
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
import uuid
from datetime import datetime, timezone
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

try:
    import qrcode  # type: ignore
    import qrcode.image.svg  # type: ignore
    HAS_QRCODE = True
except Exception:
    HAS_QRCODE = False


BRIDGE_VERSION = "3.0.0"
BASE_DIR = Path(__file__).resolve().parent
REPO_ROOT = BASE_DIR.parent.parent


def resolve_default_dist_dir() -> Path:
    env_override = (os.environ.get("LITEDESK_ANDROID_DIST_DIR") or "").strip()
    if env_override:
        return Path(env_override).expanduser().resolve()
    return (REPO_ROOT / "dist").resolve()


def resolve_default_pc_dist_dir() -> Path:
    env_override = (os.environ.get("LITEDESK_PC_DIST_DIR") or "").strip()
    if env_override:
        return Path(env_override).expanduser().resolve()
    return (REPO_ROOT / "dist").resolve()


DIST_DIR = resolve_default_dist_dir()
PC_CLIENT_DIST_DIR = resolve_default_pc_dist_dir()
DATA_DIR = BASE_DIR / "data"
CONFIG_PATH = DATA_DIR / "config.json"
SESSIONS_PATH = DATA_DIR / "sessions.json"
DEVICES_PATH = DATA_DIR / "devices.json"
LITEDESK_RUNTIME_PATH = DATA_DIR / "litedesk-runtime.json"
LITEDESK_CERT_PATH = DATA_DIR / "litedesk" / "certs" / "server.crt"
TUNNEL_STATE_PATH = DATA_DIR / "tunnel-state.json"
PAIR_HTML_PATH = BASE_DIR / "pair.html"

BRIDGE_ALL_SCOPES: Tuple[str, ...] = ("chat", "tools", "workspace", "remote", "updates")
BRIDGE_DEFAULT_DEVICE_SCOPES: Tuple[str, ...] = ("chat", "updates")


def normalize_device_scopes(raw_scopes: Any) -> List[str]:
    if raw_scopes is None:
        return list(BRIDGE_DEFAULT_DEVICE_SCOPES)
    if isinstance(raw_scopes, str):
        items = [x.strip().lower() for x in raw_scopes.split(",") if x.strip()]
    elif isinstance(raw_scopes, (list, tuple, set)):
        items = [str(x).strip().lower() for x in raw_scopes if str(x).strip()]
    else:
        raise ValueError("scopes 必须是字符串数组或逗号分隔列表")
    if not items:
        raise ValueError("scopes 不能为空，至少选择一个最小权限")
    unknown = [s for s in items if s not in BRIDGE_ALL_SCOPES]
    if unknown:
        raise ValueError(f"包含不支持的权限 scope: {', '.join(unknown)}")
    # Preserve canonical order and deduplicate
    return [s for s in BRIDGE_ALL_SCOPES if s in items]


def hash_device_token(token: str) -> str:
    return hashlib.sha256(token.encode("utf-8")).hexdigest()

DEFAULT_MODELS = [
    {"id": "", "label": "默认模型（跟随 CLI 设置）"},
    {"id": "flash", "label": "Gemini Flash（快速响应）"},
    {"id": "pro", "label": "Gemini Pro（深度推理）"},
    {"id": "flash_lite", "label": "Gemini Flash Lite（极速轻量）"},
]

DEFAULT_EFFORTS = [
    {"id": "low", "label": "低 (low)"},
    {"id": "medium", "label": "中 (medium)"},
    {"id": "high", "label": "高 (high)"},
    {"id": "xhigh", "label": "极高 (xhigh)"},
]

DEFAULT_MODES = [
    {"id": "auto", "label": "自动执行 (auto)"},
    {"id": "accept-edits", "label": "允许编辑 (accept-edits)"},
    {"id": "plan", "label": "仅规划只读 (plan)"},
]

USER_REQUEST_RE = re.compile(r"<USER_REQUEST>\s*(.*?)\s*</USER_REQUEST>", re.DOTALL)
OAUTH_URL_RE = re.compile(r"https://accounts\.google\.com/o/oauth2/auth[^\s]+")
# Real Quick Tunnel domains are multi-word hyphenated subdomains (never api.trycloudflare.com)
TRYCLOUDFLARE_RE = re.compile(
    r"https://(?!api\.|www\.)[a-z0-9]+(?:-[a-z0-9]+)+\.trycloudflare\.com",
    re.IGNORECASE,
)
NAMED_TUNNEL_HOST_RE = re.compile(r'\\"hostname\\":\\"([a-z0-9.-]+\.[a-z]{2,})\\"', re.IGNORECASE)
NAMED_TUNNEL_HOST_PLAIN_RE = re.compile(r'"hostname"\s*:\s*"([a-z0-9.-]+\.[a-z]{2,})"', re.IGNORECASE)
PROXY_INDICATOR_HEADERS = (
    "cf-connecting-ip",
    "cf-ray",
    "cf-visitor",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-real-ip",
    "forwarded",
)


def detect_cloudflared_path() -> Optional[str]:
    candidates = [
        os.environ.get("CLOUDFLARED_PATH"),
        str(BASE_DIR / "bin" / "cloudflared.exe"),
        shutil.which("cloudflared"),
        shutil.which("cloudflared.exe"),
    ]
    for cand in candidates:
        if cand and os.path.isfile(cand):
            return os.path.abspath(cand)
    return None


def detect_windows_system_proxy() -> str:
    """Return configured HTTP proxy URL (from env or Windows Internet Settings), normalized for Go cloudflared."""
    def _normalize_proxy(raw: str) -> str:
        val = raw.strip()
        if not val:
            return ""
        if "://" not in val:
            val = "http://" + val
        # Windows registry returns "https://127.0.0.1:7890" for local HTTP CONNECT proxies;
        # Go's net/http would try TLS-to-proxy if scheme is https:// on loopback!
        parsed = urllib.parse.urlparse(val)
        if parsed.scheme == "https" and (parsed.hostname or "").lower() in ("127.0.0.1", "localhost", "::1"):
            val = "http://" + val[len("https://"):]
        return val

    for key in ("HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"):
        val = _normalize_proxy(os.environ.get(key) or "")
        if val:
            return val
    try:
        proxies = urllib.request.getproxies()
        # Prefer http proxy entry first (already http://127.0.0.1:PORT)
        for scheme in ("http", "https"):
            val = _normalize_proxy(proxies.get(scheme) or "")
            if val:
                return val
    except Exception:
        pass
    return ""


class CloudflareTunnelManager:
    """
    Manages a SINGLE shared cloudflared Quick Tunnel or Named Tunnel alongside the bridge.
    Multiplexes both agy-bridge HTTP/SSE (/api/*) and LiteDesk WebSocket signaling (/ws/litedesk)
    through one tunnel, with persistent cooldown and exponential backoff to avoid 429 rate limits.
    """

    MIN_ATTEMPT_INTERVAL_SEC = 15.0
    BASE_429_BACKOFF_SEC = 30.0
    MAX_429_BACKOFF_SEC = 300.0

    def __init__(
        self,
        port: int,
        cloudflared_path: Optional[str] = None,
        tunnel_token: str = "",
        state_path: Path = TUNNEL_STATE_PATH,
    ):
        self.port = port
        self.cloudflared_path = cloudflared_path or detect_cloudflared_path()
        self.tunnel_token = tunnel_token.strip()
        self.state_path = state_path
        self.proc: Optional[subprocess.Popen] = None
        self.public_url: str = ""
        self.status: str = "未启用"
        self.last_error: str = ""
        self.next_retry_at: float = 0.0
        self.consecutive_429: int = 0
        self._url_event = threading.Event()
        self._stop_event = threading.Event()
        self._wake_event = threading.Event()
        self._supervisor_thread: Optional[threading.Thread] = None
        self._lock = threading.Lock()
        self._load_state()

    def _load_state(self) -> None:
        if not self.state_path.is_file():
            return
        try:
            raw = json.loads(self.state_path.read_text(encoding="utf-8"))
            if isinstance(raw, dict):
                self.consecutive_429 = int(raw.get("consecutive429") or 0)
                self.next_retry_at = float(raw.get("nextAllowedAt") or 0.0)
        except Exception:
            pass

    def _save_state(self, last_attempt_at: Optional[float] = None) -> None:
        try:
            self.state_path.parent.mkdir(parents=True, exist_ok=True)
            payload = {
                "lastAttemptAt": last_attempt_at if last_attempt_at is not None else time.time(),
                "consecutive429": self.consecutive_429,
                "nextAllowedAt": self.next_retry_at,
                "lastPublicUrl": self.public_url,
                "lastError": self.last_error,
                "status": self.status,
            }
            self.state_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        except Exception:
            pass

    def retry_in_seconds(self) -> int:
        if self.public_url:
            return 0
        rem = self.next_retry_at - time.time()
        return max(0, int(rem + 0.999)) if rem > 0 else 0

    def record_rate_limit(self, error_line: str) -> float:
        """Compute exponential backoff + jitter for Cloudflare 429 and persist cooldown."""
        self.consecutive_429 = min(self.consecutive_429 + 1, 6)
        base = min(self.MAX_429_BACKOFF_SEC, self.BASE_429_BACKOFF_SEC * (2 ** (self.consecutive_429 - 1)))
        delay = base + random.uniform(1.0, 8.0)
        self.next_retry_at = time.time() + delay
        self.last_error = error_line[-180:]
        self.status = f"Cloudflare 429 限流，{int(delay)} 秒后自动重试（局域网可立即使用）"
        self._save_state()
        return delay

    def start(self, wait_seconds: float = 15.0) -> Optional[str]:
        if not self.cloudflared_path or not os.path.isfile(self.cloudflared_path):
            self.status = "未找到 cloudflared.exe"
            self.last_error = "请先安装 cloudflared.exe 到 bridge/bin/cloudflared.exe"
            return None

        with self._lock:
            if self._supervisor_thread is not None and self._supervisor_thread.is_alive():
                return self.public_url or None
            self._stop_event.clear()
            self._url_event.clear()
            self.public_url = ""
            self.last_error = ""
            self.status = "正在建立 Cloudflare 单通道 HTTPS/WSS 隧道..."
            self._supervisor_thread = threading.Thread(target=self._supervise_loop, daemon=True)
            self._supervisor_thread.start()

        # If we are already inside a long 429 cooldown, don't stall startup; retry happens in background
        rem = self.retry_in_seconds()
        if not self.tunnel_token and rem > wait_seconds:
            self.status = f"Cloudflare 冷却中，{rem} 秒后自动重试（局域网可立即使用）"
            return None

        self._url_event.wait(timeout=wait_seconds)
        return self.public_url or None

    def _build_cmd(self) -> List[str]:
        if self.tunnel_token:
            return [
                self.cloudflared_path or "",
                "tunnel",
                "--no-autoupdate",
                "--protocol",
                "http2",
                "run",
                "--token",
                self.tunnel_token,
            ]
        return [
            self.cloudflared_path or "",
            "tunnel",
            "--no-autoupdate",
            "--protocol",
            "http2",
            "--url",
            f"http://127.0.0.1:{self.port}",
        ]

    def _sleep_interruptible(self, seconds: float) -> bool:
        """Sleep up to `seconds`, waking early on stop or manual reconnect. Returns True if stopped."""
        deadline = time.time() + max(0.0, seconds)
        while time.time() < deadline:
            if self._stop_event.is_set():
                return True
            if self._wake_event.is_set():
                self._wake_event.clear()
                return False
            remaining = min(0.5, deadline - time.time())
            if remaining > 0:
                self._wake_event.wait(timeout=remaining)
        return self._stop_event.is_set()

    def reconnect_now(self, wait_seconds: float = 10.0) -> Optional[str]:
        """Reset 429 cooldown and immediately reconnect (for explicit user reconnect after switching VPN/TUN)."""
        self.consecutive_429 = 0
        self.next_retry_at = 0.0
        self.last_error = ""
        self.public_url = ""
        self._url_event.clear()
        self.status = "正在手动重连 Cloudflare 单通道隧道..."
        self._save_state(last_attempt_at=0.0)

        proc = self.proc
        if proc is not None:
            try:
                proc.terminate()
            except Exception:
                pass

        if self._supervisor_thread is None or not self._supervisor_thread.is_alive():
            return self.start(wait_seconds=wait_seconds)

        self._wake_event.set()
        self._url_event.wait(timeout=wait_seconds)
        return self.public_url or None

    def _supervise_loop(self) -> None:
        creationflags = 0x08000000 if os.name == "nt" else 0
        sys_proxy = detect_windows_system_proxy()
        # Prefer system proxy when present (handles China networks where direct api.trycloudflare.com times out)
        use_proxy = bool(sys_proxy)
        while not self._stop_event.is_set():
            # Enforce cooldown before quick-tunnel provisioning to prevent 429
            if not self.tunnel_token:
                now = time.time()
                if self.next_retry_at > now:
                    wait_sec = self.next_retry_at - now
                    self.status = f"Cloudflare 冷却中，{int(wait_sec + 0.999)} 秒后自动重试（局域网可立即使用）"
                    self._url_event.set()
                    if self._sleep_interruptible(wait_sec):
                        break
                    self._url_event.clear()

            self.public_url = ""
            route_hint = "系统代理" if (use_proxy and sys_proxy) else "直连"
            self.status = f"正在建立 Cloudflare 单通道 HTTPS/WSS 隧道（{route_hint}）..."
            attempt_ts = time.time()
            if not self.tunnel_token:
                # Always enforce minimum spacing between consecutive quick-tunnel attempts
                self.next_retry_at = attempt_ts + self.MIN_ATTEMPT_INTERVAL_SEC
                self._save_state(last_attempt_at=attempt_ts)

            env = dict(os.environ)
            if use_proxy and sys_proxy:
                env["HTTPS_PROXY"] = sys_proxy
                env["HTTP_PROXY"] = sys_proxy
                env["NO_PROXY"] = "127.0.0.1,localhost,::1"
                env["no_proxy"] = "127.0.0.1,localhost,::1"
            else:
                for k in ("HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"):
                    env.pop(k, None)

            try:
                proc = subprocess.Popen(
                    self._build_cmd(),
                    env=env,
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.STDOUT,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    bufsize=1,
                    creationflags=creationflags,
                )
            except Exception as e:
                self.last_error = str(e)
                self.status = "启动 cloudflared 失败"
                self._url_event.set()
                if self._stop_event.wait(timeout=20.0):
                    break
                continue

            self.proc = proc
            saw_429 = False
            saw_timeout = False
            got_url = False

            try:
                if proc.stdout:
                    for raw in proc.stdout:
                        if self._stop_event.is_set():
                            break
                        line = raw.strip()
                        if not line:
                            continue
                        lower_line = line.lower()
                        if "status 429" in lower_line or "too many requests" in lower_line:
                            saw_429 = True
                            self.last_error = line[-180:]
                            continue
                        if "context deadline exceeded" in lower_line or "client.timeout" in lower_line or "i/o timeout" in lower_line:
                            saw_timeout = True
                            self.last_error = line[-180:]
                            continue
                        if "failed" in lower_line or " err " in lower_line or lower_line.startswith("err"):
                            self.last_error = line[-180:]
                            continue
                        m = TRYCLOUDFLARE_RE.search(line)
                        if m and not self.public_url:
                            self.public_url = m.group(0)
                            got_url = True
                            self.consecutive_429 = 0
                            self.next_retry_at = 0.0
                            self.last_error = ""
                            self.status = f"Cloudflare 单通道公网隧道已就绪（{route_hint}）"
                            self._save_state(last_attempt_at=attempt_ts)
                            self._url_event.set()
                            print(f"[Tunnel] 单通道公网地址已就绪：{self.public_url} (LiteDesk WSS: {self.public_url.replace('https://', 'wss://')}/ws/litedesk)", flush=True)
                        elif "Registered tunnel connection" in line:
                            self.consecutive_429 = 0
                            self.next_retry_at = 0.0
                            self.last_error = ""
                            self.status = f"Cloudflare 固定隧道已连接（{route_hint}）"
                            if self.tunnel_token:
                                got_url = True
                                self._save_state(last_attempt_at=attempt_ts)
                                self._url_event.set()
                        elif self.tunnel_token and "Updated to new configuration" in line:
                            hm = NAMED_TUNNEL_HOST_RE.search(line) or NAMED_TUNNEL_HOST_PLAIN_RE.search(line)
                            if hm:
                                discovered_url = f"https://{hm.group(1)}"
                                self.public_url = discovered_url
                                self.status = f"Cloudflare 固定隧道已就绪（{route_hint}）"
                                self._save_state(last_attempt_at=attempt_ts)
                                self._url_event.set()
                                print(f"[Tunnel] 固定隧道域名已自动同步：{discovered_url} (LiteDesk WSS: wss://{hm.group(1)}/ws/litedesk)", flush=True)
                            else:
                                print(f"[Tunnel] Named Tunnel 配置更新：{line[-240:]}", flush=True)
            except Exception as e:
                self.last_error = str(e)
            finally:
                try:
                    proc.wait(timeout=2)
                except Exception:
                    pass
                if self.proc is proc:
                    self.proc = None

            if self._stop_event.is_set():
                break

            if saw_429:
                # If proxy exit hit 429, switch route on next retry after backoff
                if sys_proxy:
                    use_proxy = not use_proxy
                delay = self.record_rate_limit(self.last_error or "status 429")
                print(f"[Tunnel] 检测到 Cloudflare 429 限流，将在 {int(delay)} 秒后自动重试...", flush=True)
                self._url_event.set()
                continue

            if saw_timeout and sys_proxy:
                # Toggle between proxy and direct when one route times out
                use_proxy = not use_proxy
                self.next_retry_at = time.time() + 3.0
                self.status = "当前线路超时，正在自动切换线路重试..."
                self._save_state()
                self._url_event.set()
                if self._sleep_interruptible(3.0):
                    break
                continue

            # Non-429 exit (network drop or transient error)
            self.public_url = ""
            wait_after_exit = 20.0 if not got_url else 10.0
            self.next_retry_at = time.time() + wait_after_exit
            self.status = f"隧道连接断开，{int(wait_after_exit)} 秒后自动重连..."
            self._save_state()
            self._url_event.set()
            if self._sleep_interruptible(wait_after_exit):
                break

    def stop(self) -> None:
        self._stop_event.set()
        self._wake_event.set()
        self._url_event.set()
        proc = self.proc
        self.proc = None
        if proc is not None:
            try:
                proc.terminate()
                proc.wait(timeout=3)
            except Exception:
                try:
                    proc.kill()
                except Exception:
                    pass


def _pem_cert_sha256_hex(pem_path: Path) -> str:
    try:
        pem = pem_path.read_text(encoding="utf-8")
        m = re.search(r"-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----", pem, re.DOTALL)
        if not m:
            return ""
        der = base64.b64decode(re.sub(r"\s+", "", m.group(1)))
        return hashlib.sha256(der).hexdigest().upper()
    except Exception:
        return ""


def is_process_running(exe_name: str) -> bool:
    """Return True if a process with the given executable name is currently running."""
    if not exe_name:
        return False
    try:
        if os.name == "nt":
            creationflags = 0x08000000  # CREATE_NO_WINDOW
            proc = subprocess.run(
                ["tasklist", "/FI", f"IMAGENAME eq {exe_name}", "/NH"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=3,
                creationflags=creationflags,
            )
            return exe_name.lower() in (proc.stdout or "").lower()
        proc = subprocess.run(
            ["pgrep", "-f", exe_name],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            timeout=3,
        )
        return proc.returncode == 0
    except Exception:
        return False


def now_ms() -> int:
    return int(time.time() * 1000)


def iso_to_ms(iso_str: Optional[str]) -> int:
    if not iso_str:
        return 0
    try:
        cleaned = iso_str.replace("Z", "+00:00")
        dt = datetime.fromisoformat(cleaned)
        return int(dt.timestamp() * 1000)
    except Exception:
        return 0


def detect_agy_path() -> Optional[str]:
    candidates = [
        os.environ.get("AGY_PATH"),
        os.environ.get("AGY_CLI_PATH", ""),
        shutil.which("agy"),
        shutil.which("agy.exe"),
    ]
    for cand in candidates:
        if cand and os.path.isfile(cand):
            return os.path.abspath(cand)
    return None


def _is_ignored_virtual_ip(ip: str) -> bool:
    """Exclude loopback, APIPA link-local, and Clash/VPN TUN Fake-IP (198.18.0.0/15)."""
    return (
        not ip
        or ip.startswith("127.")
        or ip.startswith("169.254.")
        or ip.startswith("198.18.")
        or ip.startswith("198.19.")
        or ip.startswith("0.")
    )


def _lan_ip_priority(ip: str) -> Tuple[int, str]:
    """Lower tuple sorts first: real Wi-Fi/Ethernet LAN > private gateway/VMnet > VPN/other."""
    is_gateway_dot1 = ip.endswith(".1")
    if ip.startswith("192.168."):
        return (0 if not is_gateway_dot1 else 3, ip)
    if ip.startswith("10."):
        return (1 if not is_gateway_dot1 else 4, ip)
    if ip.startswith("172."):
        parts = ip.split(".")
        if len(parts) == 4 and parts[1].isdigit() and 16 <= int(parts[1]) <= 31:
            return (2 if not is_gateway_dot1 else 5, ip)
    return (6, ip)


def list_all_lan_ips() -> List[str]:
    ips: List[str] = []
    # Check default-route IP first (skipped automatically if TUN 198.18.x.x hijacked default route)
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            s.connect(("8.8.8.8", 80))
            ip = s.getsockname()[0]
            if not _is_ignored_virtual_ip(ip):
                ips.append(ip)
        finally:
            s.close()
    except Exception:
        pass
    try:
        for info in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
            ip = info[4][0]
            if not _is_ignored_virtual_ip(ip) and ip not in ips:
                ips.append(ip)
    except Exception:
        pass
    if not ips:
        return ["127.0.0.1"]
    ips.sort(key=_lan_ip_priority)
    return ips


def detect_primary_lan_ip() -> str:
    return list_all_lan_ips()[0]


class BridgeConfig:
    def __init__(self, data: Dict[str, Any]):
        self.host: str = data.get("host", "0.0.0.0")
        self.port: int = int(data.get("port", 8765))
        self.token: str = data.get("token") or secrets.token_urlsafe(24)
        self.agy_path: Optional[str] = data.get("agyPath") or detect_agy_path()
        self.default_workspace: str = data.get("defaultWorkspace") or os.environ.get("AGY_DEFAULT_WORKSPACE") or str(Path.cwd())
        self.workspace_roots: List[str] = data.get("workspaceRoots") or [self.default_workspace]
        self.brain_dir: str = data.get("brainDir") or str(Path.home() / ".gemini" / "antigravity" / "brain")
        self.auto_approve_in_auto_mode: bool = bool(data.get("autoApproveInAutoMode", True))
        self.custom_public_url: str = data.get("customPublicUrl", "")
        self.cloudflare_tunnel_token: str = data.get("cloudflareTunnelToken", "")

    def to_dict(self) -> Dict[str, Any]:
        return {
            "host": self.host,
            "port": self.port,
            "token": self.token,
            "agyPath": self.agy_path,
            "defaultWorkspace": self.default_workspace,
            "workspaceRoots": self.workspace_roots,
            "brainDir": self.brain_dir,
            "autoApproveInAutoMode": self.auto_approve_in_auto_mode,
            "customPublicUrl": self.custom_public_url,
            "cloudflareTunnelToken": self.cloudflare_tunnel_token,
        }

    @classmethod
    def load_or_create(cls, path: Path = CONFIG_PATH) -> "BridgeConfig":
        path.parent.mkdir(parents=True, exist_ok=True)
        if path.is_file():
            try:
                raw = json.loads(path.read_text(encoding="utf-8"))
                cfg = cls(raw)
                # Ensure freshly detected agy path is saved if previously null
                if not raw.get("agyPath") and cfg.agy_path:
                    cfg.save(path)
                return cfg
            except Exception:
                pass
        cfg = cls({})
        cfg.save(path)
        return cfg

    def save(self, path: Path = CONFIG_PATH) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(self.to_dict(), ensure_ascii=False, indent=2), encoding="utf-8")


def parse_desktop_transcript(conv_id: str, transcript_path: Path) -> Optional[Dict[str, Any]]:
    """Parse Antigravity Desktop's transcript.jsonl into structured native messages."""
    try:
        stat = transcript_path.stat()
    except OSError:
        return None

    messages: List[Dict[str, Any]] = []
    title = ""
    last_preview = ""
    last_ts = int(stat.st_mtime * 1000)
    first_ts = last_ts
    current_assistant: Optional[Dict[str, Any]] = None

    def flush_assistant() -> None:
        nonlocal current_assistant, last_preview
        if current_assistant is not None:
            has_body = bool(
                current_assistant.get("content")
                or current_assistant.get("thinking")
                or current_assistant.get("toolCalls")
            )
            if has_body:
                messages.append(current_assistant)
                if current_assistant.get("content"):
                    last_preview = current_assistant["content"].strip().replace("\n", " ")[:120]
            current_assistant = None

    try:
        with transcript_path.open("r", encoding="utf-8", errors="replace") as f:
            for raw_line in f:
                raw_line = raw_line.strip()
                if not raw_line:
                    continue
                try:
                    step = json.loads(raw_line)
                except Exception:
                    continue

                step_type = step.get("type", "")
                step_ts = iso_to_ms(step.get("created_at")) or last_ts
                if first_ts == last_ts and step_ts:
                    first_ts = step_ts
                if step_ts > last_ts:
                    last_ts = step_ts

                if step_type == "USER_INPUT":
                    flush_assistant()
                    raw_content = str(step.get("content") or "")
                    m = USER_REQUEST_RE.search(raw_content)
                    clean_text = (m.group(1) if m else raw_content).strip()
                    if not clean_text:
                        continue
                    if not title:
                        title = clean_text.replace("\n", " ")[:48]
                    last_preview = clean_text.replace("\n", " ")[:120]
                    messages.append(
                        {
                            "id": f"u-{step.get('step_index', len(messages))}",
                            "role": "user",
                            "content": clean_text,
                            "thinking": "",
                            "toolCalls": [],
                            "createdAt": step_ts,
                            "model": "",
                            "durationSeconds": 0.0,
                            "totalTokens": 0,
                            "isError": False,
                        }
                    )
                elif step_type == "PLANNER_RESPONSE":
                    if current_assistant is None:
                        current_assistant = {
                            "id": f"a-{step.get('step_index', len(messages))}",
                            "role": "assistant",
                            "content": "",
                            "thinking": "",
                            "toolCalls": [],
                            "createdAt": step_ts,
                            "model": str(step.get("model") or ""),
                            "durationSeconds": 0.0,
                            "totalTokens": 0,
                            "isError": False,
                        }

                    thinking = str(step.get("thinking") or "").strip()
                    if thinking:
                        if current_assistant["thinking"]:
                            current_assistant["thinking"] += "\n\n" + thinking
                        else:
                            current_assistant["thinking"] = thinking

                    content = str(step.get("content") or "").strip()
                    if content:
                        if current_assistant["content"]:
                            current_assistant["content"] += "\n\n" + content
                        else:
                            current_assistant["content"] = content

                    if step.get("model"):
                        current_assistant["model"] = str(step["model"])

                    in_tok = int(step.get("input_tokens") or 0)
                    out_tok = int(step.get("output_tokens") or 0)
                    current_assistant["totalTokens"] += in_tok + out_tok

                    tool_calls = step.get("tool_calls") or []
                    if isinstance(tool_calls, list):
                        for tc in tool_calls:
                            if not isinstance(tc, dict):
                                continue
                            t_name = str(tc.get("name") or tc.get("tool_name") or "tool")
                            t_args = tc.get("arguments") or tc.get("args") or tc.get("parameters") or ""
                            if not isinstance(t_args, str):
                                t_args = json.dumps(t_args, ensure_ascii=False)
                            current_assistant["toolCalls"].append(
                                {
                                    "stepIndex": int(step.get("step_index") or 0),
                                    "name": t_name,
                                    "state": "DONE",
                                    "parameters": t_args[:600],
                                    "output": "",
                                    "error": "",
                                    "durationSeconds": 0.0,
                                }
                            )
    except Exception:
        return None

    flush_assistant()
    if not messages:
        return None

    return {
        "id": f"desktop:{conv_id}",
        "source": "desktop",
        "agyConversationId": conv_id,
        "title": title or f"桌面会话 {conv_id[:8]}",
        "workspace": "",
        "model": next((m["model"] for m in reversed(messages) if m.get("model")), ""),
        "effort": "",
        "mode": "desktop-sync",
        "createdAt": first_ts,
        "updatedAt": last_ts,
        "messageCount": len(messages),
        "lastPreview": last_preview,
        "isRunning": False,
        "messages": messages,
    }


class AgyStreamWorker:
    """Holds one persistent warmed `agy --input-format stream-json --output-format stream-json` process."""

    def __init__(
        self,
        agy_path: str,
        workspace: str,
        model: str,
        effort: str,
        mode: str,
        agy_conversation_id: Optional[str],
        auto_approve_in_auto_mode: bool,
    ):
        self.agy_path = agy_path
        self.workspace = workspace
        self.model = model
        self.effort = effort
        self.mode = mode
        self.agy_conversation_id = agy_conversation_id
        self.auto_approve_in_auto_mode = auto_approve_in_auto_mode

        self.proc: Optional[subprocess.Popen] = None
        self.stdout_queue: "queue.Queue[Optional[str]]" = queue.Queue()
        self.stderr_lines: List[str] = []
        self.lock = threading.Lock()
        self._closed = False

    def signature(self) -> Tuple[str, str, str, str]:
        return (self.workspace, self.model, self.effort, self.mode)

    def is_alive(self) -> bool:
        return self.proc is not None and self.proc.poll() is None and not self._closed

    def start(self) -> None:
        if self.is_alive():
            return

        cmd = [
            self.agy_path,
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
        ]
        if self.model:
            cmd.extend(["--model", self.model])
        if self.effort:
            cmd.extend(["--effort", self.effort])
        if self.mode:
            cmd.extend(["--mode", self.mode])
        if self.mode == "auto" and self.auto_approve_in_auto_mode:
            cmd.append("--dangerously-skip-permissions")
        if self.agy_conversation_id:
            cmd.extend(["--conversation", self.agy_conversation_id])

        cwd = self.workspace if self.workspace and os.path.isdir(self.workspace) else None
        creationflags = 0x08000000 if os.name == "nt" else 0  # CREATE_NO_WINDOW

        self.stderr_lines = []
        self.stdout_queue = queue.Queue()
        self._closed = False

        self.proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            cwd=cwd,
            text=True,
            encoding="utf-8",
            errors="replace",
            bufsize=1,
            creationflags=creationflags,
        )

        threading.Thread(target=self._pump_stdout, daemon=True).start()
        threading.Thread(target=self._pump_stderr, daemon=True).start()

    def _pump_stdout(self) -> None:
        proc = self.proc
        if not proc or not proc.stdout:
            self.stdout_queue.put(None)
            return
        try:
            for line in proc.stdout:
                self.stdout_queue.put(line)
        except Exception:
            pass
        finally:
            self.stdout_queue.put(None)

    def _pump_stderr(self) -> None:
        proc = self.proc
        if not proc or not proc.stderr:
            return
        try:
            for line in proc.stderr:
                cleaned = line.rstrip()
                if cleaned:
                    self.stderr_lines.append(cleaned)
                    if len(self.stderr_lines) > 80:
                        self.stderr_lines = self.stderr_lines[-80:]
        except Exception:
            pass

    def send_user_prompt(self, prompt: str) -> None:
        self.start()
        assert self.proc is not None and self.proc.stdin is not None
        payload = json.dumps({"event": "user", "message": {"content": prompt}}, ensure_ascii=False)
        self.proc.stdin.write(payload + "\n")
        self.proc.stdin.flush()

    def stop(self) -> None:
        self._closed = True
        proc = self.proc
        self.proc = None
        if proc is not None:
            try:
                if proc.stdin:
                    proc.stdin.close()
            except Exception:
                pass
            try:
                proc.terminate()
                proc.wait(timeout=2)
            except Exception:
                try:
                    proc.kill()
                except Exception:
                    pass


class BridgeState:
    def __init__(
        self,
        config: BridgeConfig,
        sessions_path: Path = SESSIONS_PATH,
        litedesk_runtime_path: Path = LITEDESK_RUNTIME_PATH,
        litedesk_port: int = 9443,
        litedesk_tls: bool = True,
        litedesk_cert_path: Path = LITEDESK_CERT_PATH,
        dist_dir: Optional[Path] = None,
        pc_dist_dir: Optional[Path] = None,
        devices_path: Optional[Path] = None,
    ):
        self.config = config
        self.sessions_path = sessions_path
        self.devices_path = (
            devices_path
            if devices_path is not None
            else (sessions_path.parent / "devices.json" if sessions_path != SESSIONS_PATH else DEVICES_PATH)
        )
        self.litedesk_runtime_path = litedesk_runtime_path
        self.litedesk_port = litedesk_port
        self.litedesk_tls = litedesk_tls
        self.litedesk_cert_path = litedesk_cert_path
        self.dist_dir = dist_dir if dist_dir is not None else resolve_default_dist_dir()
        self.pc_dist_dir = pc_dist_dir if pc_dist_dir is not None else resolve_default_pc_dist_dir()
        self._apk_hash_cache: Dict[Tuple[str, int, int], str] = {}
        self.lock = threading.RLock()
        self.sessions: Dict[str, Dict[str, Any]] = {}
        self.devices: Dict[str, Dict[str, Any]] = {}
        self._active_device_sockets: Dict[str, set] = {}
        self.workers: Dict[str, AgyStreamWorker] = {}
        self.running_sessions: set = set()
        self._agy_auth_cache: Tuple[float, Optional[bool], str] = (0.0, None, "正在后台检测 agy CLI...")
        self._agy_models_cache: List[Dict[str, str]] = list(DEFAULT_MODELS)
        self._agy_check_in_progress = False
        self.tunnel_manager: Optional[CloudflareTunnelManager] = None
        self._load_sessions()
        self._load_devices()

    def _load_devices(self) -> None:
        if self.devices_path.is_file():
            try:
                raw = json.loads(self.devices_path.read_text(encoding="utf-8"))
                if isinstance(raw, dict):
                    self.devices = raw
            except Exception:
                self.devices = {}

    def _save_devices(self) -> None:
        self.devices_path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.devices_path.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(self.devices, indent=2, ensure_ascii=False), encoding="utf-8")
        tmp.replace(self.devices_path)

    @staticmethod
    def _public_device_view(rec: Dict[str, Any]) -> Dict[str, Any]:
        return {
            "deviceId": rec.get("deviceId", ""),
            "name": rec.get("name", ""),
            "tokenPrefix": rec.get("tokenPrefix", ""),
            "scopes": list(rec.get("scopes") or []),
            "createdAt": rec.get("createdAt", 0),
            "lastUsedAt": rec.get("lastUsedAt", 0),
            "revoked": bool(rec.get("revoked", False)),
            "revokedAt": rec.get("revokedAt", 0),
        }

    def issue_device_token(self, name: str, scopes: Any = None) -> Dict[str, Any]:
        clean_name = (name or "").strip()[:64] or "Mobile Device"
        valid_scopes = normalize_device_scopes(scopes)
        device_id = f"dev_{secrets.token_hex(6)}"
        raw_token = f"agyd_{secrets.token_urlsafe(32)}"
        ts = now_ms()
        rec = {
            "deviceId": device_id,
            "name": clean_name,
            "tokenHash": hash_device_token(raw_token),
            "tokenPrefix": raw_token[:12] + "...",
            "scopes": valid_scopes,
            "createdAt": ts,
            "lastUsedAt": 0,
            "revoked": False,
            "revokedAt": 0,
        }
        with self.lock:
            self.devices[device_id] = rec
            self._save_devices()
        return {
            "device": self._public_device_view(rec),
            "token": raw_token,
        }

    def list_devices(self) -> List[Dict[str, Any]]:
        with self.lock:
            items = [self._public_device_view(rec) for rec in self.devices.values()]
        items.sort(key=lambda x: x.get("createdAt", 0), reverse=True)
        return items

    def register_device_socket(self, device_id: Optional[str], sock: Any) -> None:
        if not device_id or sock is None:
            return
        with self.lock:
            self._active_device_sockets.setdefault(device_id, set()).add(sock)

    def unregister_device_socket(self, device_id: Optional[str], sock: Any) -> None:
        if not device_id or sock is None:
            return
        with self.lock:
            bucket = self._active_device_sockets.get(device_id)
            if bucket is not None:
                bucket.discard(sock)
                if not bucket:
                    self._active_device_sockets.pop(device_id, None)

    def is_device_revoked(self, device_id: Optional[str]) -> bool:
        if not device_id:
            return False
        with self.lock:
            rec = self.devices.get(device_id)
            return bool(rec is None or rec.get("revoked"))

    def revoke_device(self, device_id: str) -> Optional[Dict[str, Any]]:
        socks_to_close: List[Any] = []
        with self.lock:
            rec = self.devices.get(device_id)
            if not rec:
                return None
            rec["revoked"] = True
            rec["revokedAt"] = now_ms()
            self._save_devices()
            socks_to_close = list(self._active_device_sockets.pop(device_id, set()))
            view = self._public_device_view(rec)
        for sock in socks_to_close:
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except Exception:
                pass
            try:
                sock.close()
            except Exception:
                pass
        return view

    def authenticate_token(self, token: str, allow_litedesk_token: bool = False) -> Optional[Dict[str, Any]]:
        if not token:
            return None
        candidate_hash = hash_device_token(token)
        with self.lock:
            for rec in self.devices.values():
                stored_hash = str(rec.get("tokenHash") or "")
                if stored_hash and secrets.compare_digest(candidate_hash, stored_hash):
                    if rec.get("revoked"):
                        return None
                    rec["lastUsedAt"] = now_ms()
                    self._save_devices()
                    return {
                        "kind": "device",
                        "deviceId": rec["deviceId"],
                        "name": rec["name"],
                        "scopes": set(rec.get("scopes") or []),
                    }
        if self.config.token and secrets.compare_digest(token, self.config.token):
            return {
                "kind": "legacy_admin",
                "deviceId": None,
                "name": "local-admin",
                "scopes": set(BRIDGE_ALL_SCOPES),
            }
        if allow_litedesk_token:
            litedesk_token = self.get_litedesk_server_token()
            if litedesk_token and secrets.compare_digest(token, litedesk_token):
                return {
                    "kind": "litedesk_pc",
                    "deviceId": None,
                    "name": "litedesk-pc",
                    "scopes": {"updates", "remote"},
                }
        return None

    def _load_sessions(self) -> None:
        if self.sessions_path.is_file():
            try:
                raw = json.loads(self.sessions_path.read_text(encoding="utf-8"))
                if isinstance(raw, dict):
                    self.sessions = raw
            except Exception:
                self.sessions = {}

    def _save_sessions(self) -> None:
        self.sessions_path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.sessions_path.with_suffix(".tmp")
        tmp.write_text(json.dumps(self.sessions, ensure_ascii=False, indent=2), encoding="utf-8")
        tmp.replace(self.sessions_path)

    def mark_agy_authenticated(self, ok: bool, msg: str) -> None:
        self._agy_auth_cache = (time.time(), ok, msg)

    def refresh_agy_auth_async(self) -> None:
        if self._agy_check_in_progress:
            return
        agy = self.config.agy_path
        if not agy or not os.path.isfile(agy):
            self._agy_auth_cache = (time.time(), False, "未检测到 agy.exe")
            return
        self._agy_check_in_progress = True

        def _probe() -> None:
            creationflags = 0x08000000 if os.name == "nt" else 0
            try:
                proc = subprocess.run(
                    [agy, "models"],
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    timeout=20,
                    creationflags=creationflags,
                )
                combined = (proc.stdout + "\n" + proc.stderr).strip()
                needs_sign_in = (
                    "Please sign in" in combined
                    or "authentication required" in combined.lower()
                )
                if proc.returncode == 0 and not needs_sign_in and len(proc.stdout.strip()) > 0:
                    parsed_models = [{"id": "", "label": "默认模型（跟随 CLI）"}]
                    for raw_line in proc.stdout.splitlines():
                        line = raw_line.strip()
                        if not line or line.startswith("Fetching"):
                            continue
                        parts = line.split("\t", 1)
                        if len(parts) == 2 and parts[0].strip():
                            parsed_models.append({"id": parts[0].strip(), "label": parts[1].strip()})
                    if len(parsed_models) > 1:
                        self._agy_models_cache = parsed_models
                    self._agy_auth_cache = (time.time(), True, "agy CLI 已登录就绪")
                elif needs_sign_in:
                    self._agy_auth_cache = (
                        time.time(),
                        False,
                        "agy CLI 尚未登录，请在电脑运行 agy 完成一次 Google 授权",
                    )
                else:
                    tail = combined.splitlines()[-1] if combined else "agy CLI 状态未知"
                    self._agy_auth_cache = (time.time(), False, tail[:160])
            except subprocess.TimeoutExpired:
                self._agy_auth_cache = (time.time(), False, "检测 agy 登录状态超时")
            except Exception as e:
                self._agy_auth_cache = (time.time(), False, str(e)[:160])
            finally:
                self._agy_check_in_progress = False

        threading.Thread(target=_probe, daemon=True).start()

    def check_agy_auth(self, force: bool = False) -> Tuple[bool, str]:
        now = time.time()
        ts, cached_ok, cached_msg = self._agy_auth_cache
        agy = self.config.agy_path
        if not agy or not os.path.isfile(agy):
            return False, "未检测到 agy.exe"
        if force or cached_ok is None or (now - ts) > 60.0:
            self.refresh_agy_auth_async()
        if cached_ok is None:
            return False, cached_msg or "正在后台检测 agy CLI..."
        return cached_ok, cached_msg

    def get_public_http_url(self) -> str:
        tm = self.tunnel_manager
        if tm and tm.public_url:
            return tm.public_url.rstrip("/")
        if self.config.custom_public_url:
            return self.config.custom_public_url.rstrip("/")
        return ""

    def _compute_file_sha256(self, file_path: Path) -> str:
        stat = file_path.stat()
        key = (str(file_path.resolve()), int(stat.st_mtime_ns), int(stat.st_size))
        cached = self._apk_hash_cache.get(key)
        if cached:
            return cached
        h = hashlib.sha256()
        with file_path.open("rb") as f:
            while True:
                chunk = f.read(65536)
                if not chunk:
                    break
                h.update(chunk)
        digest = h.hexdigest().upper()
        if len(self._apk_hash_cache) >= 8:
            self._apk_hash_cache.clear()
        self._apk_hash_cache[key] = digest
        return digest

    def get_latest_apk_info(self) -> Tuple[Dict[str, Any], Optional[Path]]:
        """Return (metadata_dict, resolved_apk_path) for OTA app updates served from dist/."""
        dist = self.dist_dir
        if not dist.is_dir():
            return ({"available": False}, None)

        manifest_path = dist / "latest.json"
        if manifest_path.is_file():
            try:
                raw = json.loads(manifest_path.read_text(encoding="utf-8-sig"))
                if isinstance(raw, dict):
                    raw_name = str(raw.get("fileName") or "").strip()
                    safe_name = Path(raw_name).name
                    # Reject path traversal or non-APK filenames
                    if (
                        safe_name
                        and safe_name == raw_name
                        and safe_name.lower().endswith(".apk")
                        and "/" not in raw_name
                        and "\\" not in raw_name
                    ):
                        apk_path = (dist / safe_name).resolve()
                        if apk_path.parent == dist.resolve() and apk_path.is_file():
                            stat = apk_path.stat()
                            sha256 = str(raw.get("sha256") or "").strip().upper()
                            if len(sha256) != 64:
                                sha256 = self._compute_file_sha256(apk_path)
                            return (
                                {
                                    "available": True,
                                    "versionCode": int(raw.get("versionCode") or 0),
                                    "versionName": str(raw.get("versionName") or "").strip(),
                                    "fileName": safe_name,
                                    "sizeBytes": int(stat.st_size),
                                    "sha256": sha256,
                                    "changelog": str(raw.get("changelog") or "").strip(),
                                    "publishedAt": int(raw.get("publishedAt") or int(stat.st_mtime * 1000)),
                                    "downloadPath": "/api/app/download",
                                },
                                apk_path,
                            )
            except Exception:
                pass

        # Fallback: scan dist/Antigravity-v*-release.apk by highest semver
        apk_re = re.compile(r"^Antigravity-v(\d+)\.(\d+)\.(\d+)-release\.apk$", re.IGNORECASE)
        candidates: List[Tuple[Tuple[int, int, int], Path, str]] = []
        for entry in dist.iterdir():
            if not entry.is_file():
                continue
            m = apk_re.match(entry.name)
            if m:
                ver_tuple = (int(m.group(1)), int(m.group(2)), int(m.group(3)))
                ver_str = f"{ver_tuple[0]}.{ver_tuple[1]}.{ver_tuple[2]}"
                candidates.append((ver_tuple, entry, ver_str))
        if not candidates:
            return ({"available": False}, None)

        candidates.sort(key=lambda item: item[0], reverse=True)
        _, best_path, best_ver = candidates[0]
        stat = best_path.stat()
        return (
            {
                "available": True,
                "versionCode": 0,
                "versionName": best_ver,
                "fileName": best_path.name,
                "sizeBytes": int(stat.st_size),
                "sha256": self._compute_file_sha256(best_path),
                "changelog": "",
                "publishedAt": int(stat.st_mtime * 1000),
                "downloadPath": "/api/app/download",
            },
            best_path,
        )

    def get_litedesk_server_token(self) -> str:
        if not self.litedesk_runtime_path.is_file():
            return ""
        try:
            raw = json.loads(self.litedesk_runtime_path.read_text(encoding="utf-8-sig"))
            if isinstance(raw, dict):
                return str(raw.get("serverToken") or "").strip()
        except Exception:
            pass
        return ""

    def get_latest_pc_client_info(self) -> Tuple[Dict[str, Any], Optional[Path]]:
        """Return (metadata_dict, resolved_installer_path) for LiteDesk PC Windows OTA updates."""
        dist = self.pc_dist_dir
        if not dist.is_dir():
            return ({"available": False}, None)

        manifest_path = dist / "latest.json"
        if manifest_path.is_file():
            try:
                raw = json.loads(manifest_path.read_text(encoding="utf-8-sig"))
                if isinstance(raw, dict):
                    raw_name = str(raw.get("fileName") or "").strip()
                    safe_name = Path(raw_name).name
                    if (
                        safe_name
                        and safe_name == raw_name
                        and safe_name.lower().endswith(".exe")
                        and "/" not in raw_name
                        and "\\" not in raw_name
                    ):
                        exe_path = (dist / safe_name).resolve()
                        if exe_path.parent == dist.resolve() and exe_path.is_file():
                            stat = exe_path.stat()
                            sha256 = str(raw.get("sha256") or "").strip().upper()
                            if len(sha256) != 64:
                                sha256 = self._compute_file_sha256(exe_path)
                            ver_name = str(raw.get("versionName") or "").strip()
                            ver_code = int(raw.get("versionCode") or 0)
                            if ver_code <= 0 and ver_name:
                                m = re.match(r"^(\d+)\.(\d+)\.(\d+)", ver_name)
                                if m:
                                    ver_code = int(m.group(1)) * 10000 + int(m.group(2)) * 100 + int(m.group(3))
                            return (
                                {
                                    "available": True,
                                    "versionCode": ver_code,
                                    "versionName": ver_name,
                                    "fileName": safe_name,
                                    "sizeBytes": int(stat.st_size),
                                    "sha256": sha256,
                                    "changelog": str(raw.get("changelog") or "").strip(),
                                    "publishedAt": int(raw.get("publishedAt") or int(stat.st_mtime * 1000)),
                                    "downloadPath": "/api/litedesk-pc/download",
                                },
                                exe_path,
                            )
            except Exception:
                pass

        # Fallback: scan dist/LiteDesk-v*-win-x64-setup.exe by highest semver
        exe_re = re.compile(r"^LiteDesk-v(\d+)\.(\d+)\.(\d+)-win-x64-setup\.exe$", re.IGNORECASE)
        candidates: List[Tuple[Tuple[int, int, int], Path, str]] = []
        for entry in dist.iterdir():
            if not entry.is_file():
                continue
            m = exe_re.match(entry.name)
            if m:
                ver_tuple = (int(m.group(1)), int(m.group(2)), int(m.group(3)))
                ver_str = f"{ver_tuple[0]}.{ver_tuple[1]}.{ver_tuple[2]}"
                candidates.append((ver_tuple, entry, ver_str))
        if not candidates:
            return ({"available": False}, None)

        candidates.sort(key=lambda item: item[0], reverse=True)
        ver_tuple, best_path, best_ver = candidates[0]
        stat = best_path.stat()
        return (
            {
                "available": True,
                "versionCode": ver_tuple[0] * 10000 + ver_tuple[1] * 100 + ver_tuple[2],
                "versionName": best_ver,
                "fileName": best_path.name,
                "sizeBytes": int(stat.st_size),
                "sha256": self._compute_file_sha256(best_path),
                "changelog": "",
                "publishedAt": int(stat.st_mtime * 1000),
                "downloadPath": "/api/litedesk-pc/download",
            },
            best_path,
        )

    def get_remote_desktop_info(self) -> Dict[str, Any]:
        host_running = is_process_running("litedesk-host.exe")
        server_running = is_process_running("litedesk-server.exe")
        if not self.litedesk_runtime_path.is_file():
            return {
                "available": False,
                "serverUrl": "",
                "publicServerUrl": "",
                "deviceId": "",
                "password": "",
                "serverToken": "",
                "certFingerprint": "",
                "insecureTls": False,
                "hostRunning": host_running,
                "serverRunning": server_running,
            }
        try:
            raw = json.loads(self.litedesk_runtime_path.read_text(encoding="utf-8-sig"))
            if not isinstance(raw, dict):
                raw = {}
        except Exception:
            raw = {}
        vps_mode = bool(raw.get("vpsMode", False))
        server_url = str(raw.get("serverUrl") or "").strip()
        public_server_url = str(raw.get("publicServerUrl") or "").strip()
        # Single-tunnel multiplexing fallback when not in dedicated VPS mode
        if not public_server_url:
            pub_http = self.get_public_http_url()
            if pub_http.startswith("https://"):
                public_server_url = "wss://" + pub_http[len("https://"):] + "/ws/litedesk"
            elif pub_http.startswith("http://"):
                public_server_url = "ws://" + pub_http[len("http://"):] + "/ws/litedesk"
        device_id = str(raw.get("deviceId") or "").strip()
        available = bool(device_id and (server_url or public_server_url))
        return {
            "available": available,
            "serverUrl": server_url,
            "publicServerUrl": public_server_url,
            "deviceId": device_id,
            # BRIDGE-05: Never expose long-lived LiteDesk host password or global serverToken to paired mobile devices.
            "password": "",
            "serverToken": "",
            "credentialsRedacted": True,
            "authMode": "invite_or_manual",
            "certFingerprint": str(raw.get("certFingerprint") or ""),
            "insecureTls": bool(raw.get("insecureTls", False)),
            "hostRunning": host_running,
            "serverRunning": True if vps_mode else server_running,
        }

    def list_workspaces(self) -> List[Dict[str, str]]:
        result: List[Dict[str, str]] = []
        seen = set()

        def add_dir(p: Path, label: Optional[str] = None) -> None:
            resolved = str(p)
            low = resolved.lower()
            if low in seen or not p.is_dir():
                return
            seen.add(low)
            result.append({"path": resolved, "name": label or p.name or resolved})

        default_p = Path(self.config.default_workspace)
        add_dir(default_p, f"{default_p.name} (默认)")

        for root_str in self.config.workspace_roots:
            root = Path(root_str)
            add_dir(root)
            if root.is_dir():
                try:
                    for child in sorted(root.iterdir(), key=lambda x: x.name.lower()):
                        if child.is_dir() and not child.name.startswith("."):
                            add_dir(child)
                except OSError:
                    pass
        return result[:30]

    def list_desktop_sessions(self, limit: int = 25) -> List[Dict[str, Any]]:
        brain = Path(self.config.brain_dir)
        if not brain.is_dir():
            return []

        candidates: List[Tuple[float, str, Path]] = []
        try:
            for entry in brain.iterdir():
                if not entry.is_dir():
                    continue
                tfile = entry / ".system_generated" / "logs" / "transcript.jsonl"
                if tfile.is_file():
                    try:
                        candidates.append((tfile.stat().st_mtime, entry.name, tfile))
                    except OSError:
                        pass
        except OSError:
            return []

        candidates.sort(key=lambda x: x[0], reverse=True)
        out: List[Dict[str, Any]] = []
        for _, conv_id, tfile in candidates[:limit]:
            parsed = parse_desktop_transcript(conv_id, tfile)
            if parsed:
                summary = dict(parsed)
                summary.pop("messages", None)
                out.append(summary)
        return out

    def get_desktop_session_detail(self, conv_id: str) -> Optional[Dict[str, Any]]:
        # Sanitize conv_id to prevent path traversal
        if not re.match(r"^[A-Za-z0-9_-]{6,80}$", conv_id):
            return None
        tfile = Path(self.config.brain_dir) / conv_id / ".system_generated" / "logs" / "transcript.jsonl"
        if not tfile.is_file():
            return None
        return parse_desktop_transcript(conv_id, tfile)

    def list_all_sessions(self) -> List[Dict[str, Any]]:
        with self.lock:
            bridge_summaries: List[Dict[str, Any]] = []
            for sid, sess in self.sessions.items():
                summary = {
                    "id": sid,
                    "source": "bridge",
                    "agyConversationId": sess.get("agyConversationId") or "",
                    "title": sess.get("title") or "新对话",
                    "workspace": sess.get("workspace") or self.config.default_workspace,
                    "model": sess.get("model") or "",
                    "effort": sess.get("effort") or "medium",
                    "mode": sess.get("mode") or "auto",
                    "createdAt": sess.get("createdAt") or 0,
                    "updatedAt": sess.get("updatedAt") or 0,
                    "messageCount": len(sess.get("messages") or []),
                    "lastPreview": sess.get("lastPreview") or "",
                    "isRunning": sid in self.running_sessions,
                }
                bridge_summaries.append(summary)

        desktop_summaries = self.list_desktop_sessions(limit=20)
        combined = bridge_summaries + desktop_summaries
        combined.sort(key=lambda x: x.get("updatedAt") or 0, reverse=True)
        return combined

    def create_session(self, payload: Dict[str, Any]) -> Dict[str, Any]:
        sid = str(uuid.uuid4())
        ts = now_ms()
        workspace = str(payload.get("workspace") or self.config.default_workspace).strip()
        if not workspace or not os.path.isdir(workspace):
            workspace = self.config.default_workspace
        sess = {
            "id": sid,
            "source": "bridge",
            "agyConversationId": str(payload.get("agyConversationId") or "").strip(),
            "title": str(payload.get("title") or "新对话").strip() or "新对话",
            "workspace": workspace,
            "model": str(payload.get("model") or "").strip(),
            "effort": str(payload.get("effort") or "medium").strip(),
            "mode": str(payload.get("mode") or "auto").strip(),
            "createdAt": ts,
            "updatedAt": ts,
            "lastPreview": "",
            "messages": [],
        }
        with self.lock:
            self.sessions[sid] = sess
            self._save_sessions()
        return self._session_with_running(sess)

    def get_session(self, session_id: str) -> Optional[Dict[str, Any]]:
        if session_id.startswith("desktop:"):
            return self.get_desktop_session_detail(session_id.split("desktop:", 1)[1])
        with self.lock:
            sess = self.sessions.get(session_id)
            if not sess:
                return None
            return self._session_with_running(sess)

    def update_session(self, session_id: str, payload: Dict[str, Any]) -> Optional[Dict[str, Any]]:
        with self.lock:
            sess = self.sessions.get(session_id)
            if not sess:
                return None
            if "title" in payload and str(payload["title"]).strip():
                sess["title"] = str(payload["title"]).strip()
            if "model" in payload:
                sess["model"] = str(payload["model"] or "").strip()
            if "effort" in payload:
                sess["effort"] = str(payload["effort"] or "medium").strip()
            if "mode" in payload:
                sess["mode"] = str(payload["mode"] or "auto").strip()
            if "workspace" in payload:
                ws = str(payload["workspace"] or "").strip()
                if ws and os.path.isdir(ws):
                    sess["workspace"] = ws
            sess["updatedAt"] = now_ms()

            # Restart warmed worker if runtime settings changed
            worker = self.workers.get(session_id)
            if worker is not None:
                new_sig = (sess["workspace"], sess["model"], sess["effort"], sess["mode"])
                if worker.signature() != new_sig and session_id not in self.running_sessions:
                    worker.stop()
                    self.workers.pop(session_id, None)

            self._save_sessions()
            return self._session_with_running(sess)

    def delete_session(self, session_id: str) -> bool:
        with self.lock:
            worker = self.workers.pop(session_id, None)
            if worker:
                worker.stop()
            self.running_sessions.discard(session_id)
            removed = self.sessions.pop(session_id, None) is not None
            if removed:
                self._save_sessions()
            return removed

    def stop_session_turn(self, session_id: str) -> bool:
        with self.lock:
            worker = self.workers.pop(session_id, None)
            self.running_sessions.discard(session_id)
        if worker:
            worker.stop()
            return True
        return False

    def shutdown(self) -> None:
        if self.tunnel_manager is not None:
            self.tunnel_manager.stop()
        with self.lock:
            workers = list(self.workers.values())
            self.workers.clear()
            self.running_sessions.clear()
        for worker in workers:
            worker.stop()

    def _session_with_running(self, sess: Dict[str, Any]) -> Dict[str, Any]:
        copy = dict(sess)
        copy["messageCount"] = len(sess.get("messages") or [])
        copy["isRunning"] = sess["id"] in self.running_sessions
        return copy

    def get_or_create_worker(self, session_id: str) -> AgyStreamWorker:
        with self.lock:
            sess = self.sessions[session_id]
            agy = self.config.agy_path
            if not agy or not os.path.isfile(agy):
                raise RuntimeError("未找到 agy.exe，请检查 bridge/data/config.json 中的 agyPath")
            existing = self.workers.get(session_id)
            desired_sig = (
                sess.get("workspace") or self.config.default_workspace,
                sess.get("model") or "",
                sess.get("effort") or "medium",
                sess.get("mode") or "auto",
            )
            if existing is not None and existing.is_alive() and existing.signature() == desired_sig:
                return existing
            if existing is not None:
                existing.stop()
            worker = AgyStreamWorker(
                agy_path=agy,
                workspace=desired_sig[0],
                model=desired_sig[1],
                effort=desired_sig[2],
                mode=desired_sig[3],
                agy_conversation_id=sess.get("agyConversationId") or None,
                auto_approve_in_auto_mode=self.config.auto_approve_in_auto_mode,
            )
            self.workers[session_id] = worker
            return worker

    def append_message(self, session_id: str, msg: Dict[str, Any], agy_conv_id: Optional[str] = None) -> None:
        with self.lock:
            sess = self.sessions.get(session_id)
            if not sess:
                return
            msgs = sess.setdefault("messages", [])
            msgs.append(msg)
            ts = now_ms()
            sess["updatedAt"] = ts
            if agy_conv_id:
                sess["agyConversationId"] = agy_conv_id
            text = (msg.get("content") or "").strip().replace("\n", " ")
            if text:
                sess["lastPreview"] = text[:120]
                if msg.get("role") == "user" and (sess.get("title") in ("", "新对话")):
                    sess["title"] = text[:32]
            self._save_sessions()


def build_qr_svg(content: str) -> str:
    if not HAS_QRCODE:
        return (
            '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 240">'
            '<rect width="240" height="240" fill="#131A2A" rx="16"/>'
            '<text x="120" y="120" text-anchor="middle" fill="#94A3B8" font-size="13">'
            '请手动输入下方地址与令牌</text></svg>'
        )
    qr = qrcode.QRCode(
        version=None,
        error_correction=qrcode.constants.ERROR_CORRECT_M,
        box_size=8,
        border=2,
    )
    qr.add_data(content)
    qr.make(fit=True)
    img = qr.make_image(image_factory=qrcode.image.svg.SvgPathImage)
    buf = io.BytesIO()
    img.save(buf)
    return buf.getvalue().decode("utf-8")


def print_terminal_qr(content: str) -> None:
    if not HAS_QRCODE:
        return
    try:
        qr = qrcode.QRCode(border=1)
        qr.add_data(content)
        qr.make(fit=True)
        qr.print_ascii(invert=True)
    except Exception:
        pass


class BridgeRequestHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    state: BridgeState  # set on subclass

    def log_message(self, format: str, *args: Any) -> None:
        ts = datetime.now().strftime("%H:%M:%S")
        sys.stdout.write(f"[{ts}] {self.address_string()} - {format % args}\n")
        sys.stdout.flush()

    def _send_cors_headers(self) -> None:
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "Authorization, Content-Type")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, PATCH, DELETE, OPTIONS")

    def _send_json(self, obj: Any, status: int = 200) -> None:
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self._send_cors_headers()
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _send_bytes(self, body: bytes, content_type: str, status: int = 200) -> None:
        self.send_response(status)
        self._send_cors_headers()
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _read_json_body(self) -> Dict[str, Any]:
        length = int(self.headers.get("Content-Length") or "0")
        if length <= 0:
            return {}
        raw = self.rfile.read(min(length, 2 * 1024 * 1024))
        try:
            data = json.loads(raw.decode("utf-8"))
            return data if isinstance(data, dict) else {}
        except Exception:
            return {}

    def _extract_token(self, query: Dict[str, List[str]]) -> str:
        auth_header = self.headers.get("Authorization", "")
        if auth_header.lower().startswith("bearer "):
            return auth_header[7:].strip()
        if "token" in query and query["token"]:
            return query["token"][0].strip()
        return ""

    def _require_auth(
        self,
        query: Dict[str, List[str]],
        required_scope: Optional[str] = None,
        allow_litedesk_token: bool = False,
    ) -> Optional[Dict[str, Any]]:
        token = self._extract_token(query)
        principal = self.state.authenticate_token(token, allow_litedesk_token=allow_litedesk_token)
        if principal is None:
            self._send_json({"error": "认证令牌无效、缺失或设备已被吊销"}, status=401)
            return None
        if required_scope and required_scope not in principal["scopes"]:
            self._send_json(
                {
                    "error": f"权限不足：当前设备缺少 {required_scope} 权限",
                    "requiredScope": required_scope,
                    "grantedScopes": sorted(principal["scopes"]),
                },
                status=403,
            )
            return None
        return principal

    def _check_auth(self, query: Dict[str, List[str]]) -> bool:
        token = self._extract_token(query)
        return self.state.authenticate_token(token, allow_litedesk_token=False) is not None

    def _check_litedesk_pc_auth(self, query: Dict[str, List[str]]) -> bool:
        token = self._extract_token(query)
        principal = self.state.authenticate_token(token, allow_litedesk_token=True)
        return principal is not None and "updates" in principal["scopes"]

    def _is_loopback_client(self) -> bool:
        """
        Strict local-only check: must arrive directly on 127.0.0.1/::1 (NOT 127.0.0.2 used by frpc),
        come from loopback peer, have NO reverse-proxy headers, and use localhost/127.0.0.1 Host.
        Prevents remote visitors arriving via frpc or cloudflared from accessing /pair or /api/local/*
        even if they forge the HTTP Host header.
        """
        try:
            local_ip = self.connection.getsockname()[0]
            if local_ip not in ("127.0.0.1", "::1"):
                return False
        except Exception:
            return False
        client_ip = self.client_address[0]
        if client_ip not in ("127.0.0.1", "::1", "localhost"):
            return False
        for hdr in PROXY_INDICATOR_HEADERS:
            if self.headers.get(hdr):
                return False
        host_hdr = (self.headers.get("Host") or "").strip().lower()
        if not host_hdr:
            return False
        host_only = host_hdr.split(":", 1)[0]
        return host_only in ("127.0.0.1", "localhost", "[::1]")

    def do_OPTIONS(self) -> None:
        self.send_response(HTTPStatus.NO_CONTENT)
        self._send_cors_headers()
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path.rstrip("/") or "/"
        query = urllib.parse.parse_qs(parsed.query)

        # Local-only pairing UI (never expose raw token to unauthenticated remote LAN requests!)
        if path in ("/", "/pair"):
            if not self._is_loopback_client():
                self._send_json({"error": "配对页面仅限电脑本机浏览器访问 (http://127.0.0.1:8765/pair)"}, status=403)
                return
            html = PAIR_HTML_PATH.read_text(encoding="utf-8") if PAIR_HTML_PATH.is_file() else "<h1>Antigravity Bridge</h1>"
            self._send_bytes(html.encode("utf-8"), "text/html; charset=utf-8")
            return

        if path == "/api/pair-info":
            if not self._is_loopback_client():
                self._send_json({"error": "Forbidden"}, status=403)
                return
            agy_ok, agy_msg = self.state.check_agy_auth(force=("refresh" in query))
            ips = list_all_lan_ips()
            primary_ip = ips[0]
            port = self.state.config.port
            lan_default_url = f"http://{primary_ip}:{port}"
            tm = self.state.tunnel_manager
            public_url = (tm.public_url if tm and tm.public_url else "") or self.state.config.custom_public_url
            preferred_url = public_url or lan_default_url
            frpc_alive = bool(public_url and not tm and is_process_running("frpc.exe"))
            tunnel_status_str = (
                tm.status
                if tm
                else ("自建 VPS 专属隧道已连接 (frpc)" if frpc_alive else ("固定公网地址" if public_url else "未启用公网隧道"))
            )
            self._send_json(
                {
                    "hostname": socket.gethostname(),
                    "port": port,
                    "token": self.state.config.token,
                    "primaryUrl": preferred_url,
                    "publicTunnelUrl": public_url,
                    "tunnelStatus": tunnel_status_str,
                    "tunnelRetryInSeconds": tm.retry_in_seconds() if tm else 0,
                    "tunnelLastError": tm.last_error if tm else "",
                    "lanUrls": [f"http://{ip}:{port}" for ip in ips],
                    "customPublicUrl": self.state.config.custom_public_url,
                    "agyPath": self.state.config.agy_path or "",
                    "agyAuthenticated": agy_ok,
                    "agyStatusMessage": agy_msg,
                    "version": BRIDGE_VERSION,
                    "devices": self.state.list_devices(),
                    "availableScopes": list(BRIDGE_ALL_SCOPES),
                    "defaultScopes": list(BRIDGE_DEFAULT_DEVICE_SCOPES),
                }
            )
            return

        if path == "/api/local/devices":
            if not self._is_loopback_client():
                self._send_json({"error": "Forbidden"}, status=403)
                return
            self._send_json(
                {
                    "devices": self.state.list_devices(),
                    "availableScopes": list(BRIDGE_ALL_SCOPES),
                    "defaultScopes": list(BRIDGE_DEFAULT_DEVICE_SCOPES),
                }
            )
            return

        if path == "/api/pair-qr.svg":
            if not self._is_loopback_client():
                self._send_json({"error": "Forbidden"}, status=403)
                return
            target_url = (query.get("url") or [f"http://{detect_primary_lan_ip()}:{self.state.config.port}"])[0].strip()
            name = (query.get("name") or [socket.gethostname()])[0].strip()
            device_name = (query.get("deviceName") or [""])[0].strip()
            qr_token = (query.get("deviceToken") or [""])[0].strip()
            qr_params: Dict[str, str] = {"url": target_url, "name": name}
            if device_name and not qr_token:
                raw_scopes = (query.get("scopes") or [None])[0]
                try:
                    issued = self.state.issue_device_token(device_name, scopes=raw_scopes)
                except ValueError as ve:
                    self._send_json({"error": str(ve)}, status=400)
                    return
                qr_token = issued["token"]
                qr_params["deviceId"] = issued["device"]["deviceId"]
            qr_params["token"] = qr_token or self.state.config.token
            pair_uri = "antigravity://pair?" + urllib.parse.urlencode(qr_params)
            svg = build_qr_svg(pair_uri)
            self._send_bytes(svg.encode("utf-8"), "image/svg+xml; charset=utf-8")
            return

        if path == "/api/health":
            agy_ok, agy_msg = self.state.check_agy_auth()
            tm = self.state.tunnel_manager
            pub_url = self.state.get_public_http_url()
            frpc_alive = bool(pub_url and not tm and is_process_running("frpc.exe"))
            tunnel_status_str = (
                tm.status
                if tm
                else ("自建 VPS 专属隧道已连接 (frpc)" if frpc_alive else ("固定公网地址" if pub_url else "未启用公网隧道"))
            )
            self._send_json(
                {
                    "ok": True,
                    "version": BRIDGE_VERSION,
                    "hostname": socket.gethostname(),
                    "pid": os.getpid(),
                    "agyFound": bool(self.state.config.agy_path),
                    "agyAuthenticated": agy_ok,
                    "agyStatusMessage": agy_msg,
                    "desktopBrainAvailable": Path(self.state.config.brain_dir).is_dir(),
                    "publicTunnelUrl": pub_url,
                    "tunnelStatus": tunnel_status_str,
                    "tunnelRetryInSeconds": tm.retry_in_seconds() if tm else 0,
                    "tunnelLastError": tm.last_error if tm else "",
                }
            )
            return

        # Single-tunnel WebSocket reverse proxy for LiteDesk signaling (wss://<tunnel>/ws/litedesk -> 127.0.0.1:9443)
        # BRIDGE-05: When paired devices exist or a token is supplied, require active 'remote' scope
        # and track the socket so revoking a device immediately severs its WebSocket tunnel.
        if path == "/ws/litedesk":
            ws_device_id: Optional[str] = None
            raw_ws_token = self._extract_token(query)
            with self.state.lock:
                has_paired_devices = bool(self.state.devices)
            if raw_ws_token or has_paired_devices:
                principal = self._require_auth(query, required_scope="remote", allow_litedesk_token=True)
                if principal is None:
                    return
                ws_device_id = principal.get("deviceId")
            self._handle_litedesk_ws_proxy(device_id=ws_device_id)
            return

        # Dedicated LiteDesk PC Windows client OTA update endpoints (requires 'updates' scope or LiteDesk serverToken).
        if path == "/api/litedesk-pc/latest":
            if self._require_auth(query, required_scope="updates", allow_litedesk_token=True) is None:
                return
            meta, _ = self.state.get_latest_pc_client_info()
            self._send_json(meta)
            return

        if path == "/api/litedesk-pc/download":
            if self._require_auth(query, required_scope="updates", allow_litedesk_token=True) is None:
                return
            meta, exe_path = self.state.get_latest_pc_client_info()
            if not meta.get("available") or exe_path is None or not exe_path.is_file():
                self._send_json({"error": "云端尚未发布可用的 Windows 安装包"}, status=404)
                return
            stat = exe_path.stat()
            self.send_response(HTTPStatus.OK)
            self._send_cors_headers()
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(stat.st_size))
            self.send_header("Content-Disposition", f'attachment; filename="{meta["fileName"]}"')
            self.send_header("X-File-SHA256", str(meta.get("sha256") or ""))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            try:
                with exe_path.open("rb") as f:
                    while True:
                        chunk = f.read(65536)
                        if not chunk:
                            break
                        self.wfile.write(chunk)
                self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                pass
            return

        # All other /api/* routes require valid device or admin Bearer token
        principal = self._require_auth(query)
        if principal is None:
            return
        scopes = principal["scopes"]

        if path == "/api/auth/verify":
            agy_ok, agy_msg = self.state.check_agy_auth(force=("refresh" in query))
            self._send_json(
                {
                    "ok": True,
                    "version": BRIDGE_VERSION,
                    "hostname": socket.gethostname(),
                    "deviceId": principal.get("deviceId"),
                    "deviceName": principal.get("name"),
                    "scopes": sorted(scopes),
                    "defaultWorkspace": self.state.config.default_workspace if "workspace" in scopes else "",
                    "workspaces": self.state.list_workspaces() if "workspace" in scopes else [],
                    "models": self.state._agy_models_cache,
                    "efforts": DEFAULT_EFFORTS,
                    "modes": DEFAULT_MODES,
                    "agyFound": bool(self.state.config.agy_path),
                    "agyAuthenticated": agy_ok,
                    "agyStatusMessage": agy_msg,
                    "desktopBrainAvailable": Path(self.state.config.brain_dir).is_dir(),
                }
            )
            return

        if path == "/api/remote-desktop/info":
            if "remote" not in scopes:
                self._send_json({"error": "权限不足：当前设备缺少 remote 权限", "requiredScope": "remote"}, status=403)
                return
            self._send_json(self.state.get_remote_desktop_info())
            return

        if path == "/api/app/latest":
            if "updates" not in scopes:
                self._send_json({"error": "权限不足：当前设备缺少 updates 权限", "requiredScope": "updates"}, status=403)
                return
            meta, _ = self.state.get_latest_apk_info()
            self._send_json(meta)
            return

        if path == "/api/app/download":
            if "updates" not in scopes:
                self._send_json({"error": "权限不足：当前设备缺少 updates 权限", "requiredScope": "updates"}, status=403)
                return
            meta, apk_path = self.state.get_latest_apk_info()
            if not meta.get("available") or apk_path is None or not apk_path.is_file():
                self._send_json({"error": "云端尚未发布可用的 APK 安装包"}, status=404)
                return
            stat = apk_path.stat()
            self.send_response(HTTPStatus.OK)
            self._send_cors_headers()
            self.send_header("Content-Type", "application/vnd.android.package-archive")
            self.send_header("Content-Length", str(stat.st_size))
            self.send_header("Content-Disposition", f'attachment; filename="{meta["fileName"]}"')
            self.send_header("X-APK-SHA256", str(meta.get("sha256") or ""))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            try:
                with apk_path.open("rb") as f:
                    while True:
                        chunk = f.read(65536)
                        if not chunk:
                            break
                        self.wfile.write(chunk)
                self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                pass
            return

        if path == "/api/workspaces":
            if "workspace" not in scopes:
                self._send_json({"error": "权限不足：当前设备缺少 workspace 权限", "requiredScope": "workspace"}, status=403)
                return
            self._send_json({"workspaces": self.state.list_workspaces()})
            return

        if path == "/api/sessions":
            if "chat" not in scopes:
                self._send_json({"error": "权限不足：当前设备缺少 chat 权限", "requiredScope": "chat"}, status=403)
                return
            self._send_json({"sessions": self.state.list_all_sessions()})
            return

        if path.startswith("/api/sessions/"):
            if "chat" not in scopes:
                self._send_json({"error": "权限不足：当前设备缺少 chat 权限", "requiredScope": "chat"}, status=403)
                return
            session_id = urllib.parse.unquote(path[len("/api/sessions/"):])
            detail = self.state.get_session(session_id)
            if detail is None:
                self._send_json({"error": "会话不存在"}, status=404)
                return
            self._send_json({"session": detail})
            return

        self._send_json({"error": "Not Found"}, status=404)

    def do_POST(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path.rstrip("/") or "/"
        query = urllib.parse.parse_qs(parsed.query)

        # Local-only helper to immediately reconnect the single Cloudflare tunnel (resets backoff)
        if path == "/api/local/tunnel-reconnect":
            if not self._is_loopback_client():
                self._send_json({"error": "Forbidden"}, status=403)
                return
            tm = self.state.tunnel_manager
            if tm is None:
                tm = CloudflareTunnelManager(
                    port=self.state.config.port,
                    tunnel_token=self.state.config.cloudflare_tunnel_token,
                )
                self.state.tunnel_manager = tm
            pub_url = tm.reconnect_now(wait_seconds=10.0) or ""
            self._send_json(
                {
                    "ok": True,
                    "publicTunnelUrl": pub_url,
                    "tunnelStatus": tm.status,
                    "tunnelRetryInSeconds": tm.retry_in_seconds(),
                    "tunnelLastError": tm.last_error,
                }
            )
            return

        # Local-only helper to gracefully stop agy-bridge and its child tunnel
        if path == "/api/local/shutdown":
            if not self._is_loopback_client():
                self._send_json({"error": "Forbidden"}, status=403)
                return
            self._send_json({"ok": True, "pid": os.getpid()})
            def _do_shutdown() -> None:
                time.sleep(0.15)
                try:
                    self.state.shutdown()
                except Exception:
                    pass
                try:
                    self.server.shutdown()
                except Exception:
                    pass
            threading.Thread(target=_do_shutdown, daemon=True).start()
            return

        # Local-only helper to launch interactive agy sign-in terminal on PC
        if path == "/api/local/launch-agy-login":
            if not self._is_loopback_client():
                self._send_json({"error": "Forbidden"}, status=403)
                return
            agy = self.state.config.agy_path
            if not agy:
                self._send_json({"error": "未检测到 agy.exe"}, status=400)
                return
            try:
                subprocess.Popen(
                    ["cmd.exe", "/c", "start", "Antigravity CLI 登录", agy],
                    cwd=self.state.config.default_workspace if os.path.isdir(self.state.config.default_workspace) else None,
                )
                self._send_json({"ok": True})
            except Exception as e:
                self._send_json({"error": str(e)}, status=500)
            return

        # Local-only device credential issuance (BRIDGE-05)
        if path == "/api/local/devices":
            if not self._is_loopback_client():
                self._send_json({"error": "Forbidden"}, status=403)
                return
            body = self._read_json_body()
            dev_name = str(body.get("name") or "").strip() or "Mobile Device"
            raw_scopes = body.get("scopes")
            try:
                issued = self.state.issue_device_token(dev_name, scopes=raw_scopes)
            except ValueError as ve:
                self._send_json({"error": str(ve)}, status=400)
                return
            preferred_url = self.state.get_public_http_url() or f"http://{detect_primary_lan_ip()}:{self.state.config.port}"
            pair_uri = "antigravity://pair?" + urllib.parse.urlencode(
                {
                    "url": preferred_url,
                    "token": issued["token"],
                    "name": socket.gethostname(),
                    "deviceId": issued["device"]["deviceId"],
                }
            )
            self._send_json(
                {
                    "ok": True,
                    "device": issued["device"],
                    "token": issued["token"],
                    "pairUri": pair_uri,
                },
                status=201,
            )
            return

        principal = self._require_auth(query, required_scope="chat")
        if principal is None:
            return
        scopes = principal["scopes"]

        if path == "/api/sessions":
            body = self._read_json_body()
            req_mode = str(body.get("mode") or "").strip()
            if not req_mode:
                body["mode"] = "auto" if "tools" in scopes else "plan"
            elif req_mode != "plan" and "tools" not in scopes:
                self._send_json(
                    {"error": "权限不足：当前设备缺少 tools 权限，仅允许 plan 只读模式", "requiredScope": "tools"},
                    status=403,
                )
                return
            if str(body.get("workspace") or "").strip() and "workspace" not in scopes:
                self._send_json(
                    {"error": "权限不足：当前设备缺少 workspace 权限，禁止指定工作区", "requiredScope": "workspace"},
                    status=403,
                )
                return
            sess = self.state.create_session(body)
            self._send_json({"session": sess}, status=201)
            return

        if path.startswith("/api/sessions/") and path.endswith("/stop"):
            session_id = urllib.parse.unquote(path[len("/api/sessions/"):-len("/stop")])
            stopped = self.state.stop_session_turn(session_id)
            self._send_json({"ok": True, "stopped": stopped})
            return

        if path.startswith("/api/sessions/") and path.endswith("/messages"):
            session_id = urllib.parse.unquote(path[len("/api/sessions/"):-len("/messages")])
            self._handle_stream_message(session_id, principal=principal)
            return

        self._send_json({"error": "Not Found"}, status=404)

    def do_PATCH(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path.rstrip("/") or "/"
        query = urllib.parse.parse_qs(parsed.query)
        principal = self._require_auth(query, required_scope="chat")
        if principal is None:
            return
        scopes = principal["scopes"]

        if path.startswith("/api/sessions/"):
            session_id = urllib.parse.unquote(path[len("/api/sessions/"):])
            body = self._read_json_body()
            if "mode" in body and str(body.get("mode") or "").strip() != "plan" and "tools" not in scopes:
                self._send_json(
                    {"error": "权限不足：当前设备缺少 tools 权限", "requiredScope": "tools"},
                    status=403,
                )
                return
            if "workspace" in body and str(body.get("workspace") or "").strip() and "workspace" not in scopes:
                self._send_json(
                    {"error": "权限不足：当前设备缺少 workspace 权限", "requiredScope": "workspace"},
                    status=403,
                )
                return
            updated = self.state.update_session(session_id, body)
            if not updated:
                self._send_json({"error": "会话不存在或不支持修改"}, status=404)
                return
            self._send_json({"session": updated})
            return

        self._send_json({"error": "Not Found"}, status=404)

    def do_DELETE(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path.rstrip("/") or "/"
        query = urllib.parse.parse_qs(parsed.query)

        # Local-only single-device revocation (BRIDGE-05)
        if path.startswith("/api/local/devices/"):
            if not self._is_loopback_client():
                self._send_json({"error": "Forbidden"}, status=403)
                return
            dev_id = urllib.parse.unquote(path[len("/api/local/devices/"):]).strip()
            revoked = self.state.revoke_device(dev_id)
            if revoked is None:
                self._send_json({"error": "设备不存在"}, status=404)
                return
            self._send_json({"ok": True, "device": revoked})
            return

        if self._require_auth(query, required_scope="chat") is None:
            return

        if path.startswith("/api/sessions/"):
            session_id = urllib.parse.unquote(path[len("/api/sessions/"):])
            ok = self.state.delete_session(session_id)
            self._send_json({"ok": ok})
            return

        self._send_json({"error": "Not Found"}, status=404)

    def _handle_litedesk_ws_proxy(self, device_id: Optional[str] = None) -> None:
        upgrade = (self.headers.get("Upgrade") or "").strip().lower()
        if upgrade != "websocket":
            self._send_json({"error": "需要 WebSocket Upgrade 请求"}, status=426)
            return

        ws_key = self.headers.get("Sec-WebSocket-Key")
        if not ws_key:
            self._send_json({"error": "缺少 Sec-WebSocket-Key"}, status=400)
            return

        ws_version = self.headers.get("Sec-WebSocket-Version") or "13"
        upstream: Optional[socket.socket] = None
        try:
            raw_sock = socket.create_connection(("127.0.0.1", self.state.litedesk_port), timeout=6.0)
            if self.state.litedesk_tls:
                ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
                ctx.check_hostname = False
                ctx.verify_mode = ssl.CERT_NONE
                upstream = ctx.wrap_socket(raw_sock, server_hostname="127.0.0.1")
                cert_path = self.state.litedesk_cert_path
                if cert_path and cert_path.is_file():
                    expected_fp = _pem_cert_sha256_hex(cert_path)
                    peer_der = upstream.getpeercert(binary_form=True)
                    actual_fp = hashlib.sha256(peer_der).hexdigest().upper() if peer_der else ""
                    if expected_fp and actual_fp != expected_fp:
                        upstream.close()
                        self._send_json({"error": "本地 LiteDesk TLS 证书指纹校验失败"}, status=502)
                        return
            else:
                upstream = raw_sock
            upstream.settimeout(None)
        except Exception as exc:
            self._send_json({"error": f"本地 LiteDesk 信令服务不可达 (127.0.0.1:{self.state.litedesk_port}): {exc}"}, status=502)
            return

        req_lines = [
            "GET / HTTP/1.1",
            f"Host: 127.0.0.1:{self.state.litedesk_port}",
            "Upgrade: websocket",
            "Connection: Upgrade",
            f"Sec-WebSocket-Key: {ws_key}",
            f"Sec-WebSocket-Version: {ws_version}",
        ]
        for opt_hdr in ("Sec-WebSocket-Protocol", "Sec-WebSocket-Extensions", "Origin"):
            val = self.headers.get(opt_hdr)
            if val:
                req_lines.append(f"{opt_hdr}: {val}")
        handshake_req = ("\r\n".join(req_lines) + "\r\n\r\n").encode("utf-8")

        try:
            upstream.sendall(handshake_req)
            resp_buf = bytearray()
            while b"\r\n\r\n" not in resp_buf and len(resp_buf) < 16384:
                chunk = upstream.recv(4096)
                if not chunk:
                    break
                resp_buf.extend(chunk)
            if not resp_buf:
                self._send_json({"error": "LiteDesk 信令握手无响应"}, status=502)
                upstream.close()
                return

            self.connection.sendall(resp_buf)
            self.close_connection = True
            header_end = resp_buf.find(b"\r\n")
            status_line = resp_buf[:header_end].decode("ascii", errors="replace") if header_end > 0 else ""
            if " 101 " not in status_line:
                upstream.close()
                return

            # Bidirectional raw WebSocket frame tunnel
            client_sock = self.connection
            client_rfile = self.rfile
            done_evt = threading.Event()
            self.state.register_device_socket(device_id, client_sock)
            self.state.register_device_socket(device_id, upstream)

            def _c2u() -> None:
                try:
                    while not done_evt.is_set():
                        data = client_rfile.read1(16384)
                        if not data:
                            break
                        upstream.sendall(data)
                except Exception:
                    pass
                finally:
                    done_evt.set()
                    try:
                        upstream.shutdown(socket.SHUT_WR)
                    except Exception:
                        pass

            def _u2c() -> None:
                try:
                    while not done_evt.is_set():
                        data = upstream.recv(16384)
                        if not data:
                            break
                        client_sock.sendall(data)
                except Exception:
                    pass
                finally:
                    done_evt.set()
                    try:
                        client_sock.shutdown(socket.SHUT_WR)
                    except Exception:
                        pass

            t1 = threading.Thread(target=_c2u, daemon=True)
            t2 = threading.Thread(target=_u2c, daemon=True)
            t1.start()
            t2.start()
            t1.join()
            t2.join()
        except Exception:
            pass
        finally:
            self.state.unregister_device_socket(device_id, self.connection)
            self.state.unregister_device_socket(device_id, upstream)
            try:
                if upstream is not None:
                    upstream.close()
            except Exception:
                pass

    def _write_sse(self, event_name: str, data: Dict[str, Any]) -> bool:
        try:
            payload = f"event: {event_name}\ndata: {json.dumps(data, ensure_ascii=False)}\n\n".encode("utf-8")
            self.wfile.write(payload)
            self.wfile.flush()
            return True
        except Exception:
            return False

    def _write_sse_ping(self) -> bool:
        try:
            self.wfile.write(b": ping\n\n")
            self.wfile.flush()
            return True
        except Exception:
            return False

    def _handle_stream_message(self, session_id: str, principal: Optional[Dict[str, Any]] = None) -> None:
        if session_id.startswith("desktop:"):
            self._send_json({"error": "电脑桌面历史会话为只读同步模式，请点击新建原生会话进行实时对话"}, status=400)
            return

        body = self._read_json_body()
        prompt = str(body.get("prompt") or "").strip()
        if not prompt:
            self._send_json({"error": "消息内容不能为空"}, status=400)
            return

        device_id = principal.get("deviceId") if principal else None
        principal_scopes = principal.get("scopes") if principal else set(BRIDGE_ALL_SCOPES)

        with self.state.lock:
            sess = self.state.sessions.get(session_id)
            if sess is None:
                self._send_json({"error": "会话不存在"}, status=404)
                return
            sess_mode = str(sess.get("mode") or "auto").strip()
            if sess_mode != "plan" and "tools" not in principal_scopes:
                self._send_json(
                    {"error": "权限不足：当前会话启用了工具执行，设备缺少 tools 权限", "requiredScope": "tools"},
                    status=403,
                )
                return
            if session_id in self.state.running_sessions:
                self._send_json({"error": "当前会话正在回复中，请稍候或先点击停止"}, status=409)
                return
            self.state.running_sessions.add(session_id)

        self.state.register_device_socket(device_id, self.connection)

        user_msg = {
            "id": f"u-{uuid.uuid4().hex[:10]}",
            "role": "user",
            "content": prompt,
            "thinking": "",
            "toolCalls": [],
            "createdAt": now_ms(),
            "model": "",
            "durationSeconds": 0.0,
            "totalTokens": 0,
            "isError": False,
        }
        self.state.append_message(session_id, user_msg)

        # Start SSE streaming response
        self.send_response(200)
        self._send_cors_headers()
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("X-Accel-Buffering", "no")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

        accumulated_text: List[str] = []
        tool_calls_by_step: Dict[int, Dict[str, Any]] = {}
        conv_id_seen: Optional[str] = None
        active_model = ""
        final_duration = 0.0
        final_tokens = 0
        got_result = False
        error_msg = ""

        try:
            worker = self.state.get_or_create_worker(session_id)
            worker.send_user_prompt(prompt)

            last_ping = time.time()
            while True:
                if device_id and self.state.is_device_revoked(device_id):
                    error_msg = "设备访问权限已被电脑端吊销"
                    self._write_sse("error", {"message": error_msg, "revoked": True, "needsAuth": True, "authUrl": ""})
                    break
                try:
                    line = worker.stdout_queue.get(timeout=0.5)
                except queue.Empty:
                    if time.time() - last_ping >= 10.0:
                        if not self._write_sse_ping():
                            break
                        last_ping = time.time()
                    # Check if stderr indicates auth required while waiting
                    stderr_joined = "\n".join(worker.stderr_lines)
                    if "Waiting for authentication" in stderr_joined or "Please sign in" in stderr_joined:
                        m = OAUTH_URL_RE.search(stderr_joined)
                        auth_url = m.group(0) if m else ""
                        error_msg = "电脑端 agy CLI 尚未完成 Google 登录授权。请在电脑终端运行 agy（或打开配对页点击登录）完成一次授权即可使用原生对话。"
                        self._write_sse("error", {"message": error_msg, "needsAuth": True, "authUrl": auth_url})
                        worker.stop()
                        self.state.workers.pop(session_id, None)
                        break
                    continue

                if line is None:
                    # Subprocess exited unexpectedly before emitting result
                    if not got_result:
                        stderr_joined = "\n".join(worker.stderr_lines).strip()
                        needs_auth = (
                            "authentication required" in stderr_joined.lower()
                            or "Please sign in" in stderr_joined
                        )
                        m = OAUTH_URL_RE.search(stderr_joined)
                        auth_url = m.group(0) if m else ""
                        error_msg = (
                            "电脑端 agy CLI 尚未登录，请先在电脑上运行 agy 完成一次 Google 授权登录。"
                            if needs_auth
                            else (stderr_joined.splitlines()[-1] if stderr_joined else "agy 进程已停止")
                        )
                        self._write_sse("error", {"message": error_msg, "needsAuth": needs_auth, "authUrl": auth_url})
                    self.state.workers.pop(session_id, None)
                    break

                cleaned = line.strip()
                if not cleaned:
                    continue
                try:
                    evt = json.loads(cleaned)
                except Exception:
                    continue

                evt_type = evt.get("event")
                if evt_type == "init":
                    self.state.mark_agy_authenticated(True, "agy CLI 已登录就绪")
                    init_obj = evt.get("init") or {}
                    conv_id_seen = evt.get("conversation_id") or conv_id_seen
                    active_model = str(init_obj.get("model") or active_model)
                    self._write_sse(
                        "init",
                        {
                            "conversationId": conv_id_seen or "",
                            "cwd": init_obj.get("cwd", ""),
                            "model": active_model,
                            "permissionMode": init_obj.get("permission_mode", ""),
                        },
                    )
                elif evt_type == "step_update":
                    su = evt.get("step_update") or {}
                    conv_id_seen = su.get("conversation_id") or conv_id_seen
                    step_idx = int(su.get("step_index") or 0)
                    step_type = str(su.get("step_type") or "")
                    state_str = str(su.get("state") or "")
                    text_delta = su.get("text_delta")
                    if text_delta:
                        accumulated_text.append(str(text_delta))
                        if not self._write_sse("text_delta", {"stepIndex": step_idx, "delta": str(text_delta)}):
                            break

                    if step_type == "tool" or su.get("tool_name") or su.get("tool_info"):
                        tinfo = su.get("tool_info") or {}
                        tname = str(tinfo.get("name") or su.get("tool_name") or "tool")
                        params = tinfo.get("parameters")
                        params_str = (
                            params
                            if isinstance(params, str)
                            else json.dumps(params, ensure_ascii=False)
                            if params is not None
                            else ""
                        )
                        output_str = str(tinfo.get("output") or "")
                        err_obj = tinfo.get("error")
                        err_str = ""
                        if isinstance(err_obj, dict):
                            err_str = str(err_obj.get("message") or err_obj)
                        elif err_obj:
                            err_str = str(err_obj)
                        tc_entry = {
                            "stepIndex": step_idx,
                            "name": tname,
                            "state": state_str or "ACTIVE",
                            "parameters": params_str[:800],
                            "output": output_str[:1200],
                            "error": err_str[:400],
                            "durationSeconds": float(su.get("duration_seconds") or 0.0),
                        }
                        tool_calls_by_step[step_idx] = tc_entry
                        if not self._write_sse("tool_update", tc_entry):
                            break
                    elif not text_delta:
                        self._write_sse("status", {"stepIndex": step_idx, "stepType": step_type, "state": state_str})

                elif evt_type == "result":
                    got_result = True
                    res = evt.get("result") or {}
                    conv_id_seen = res.get("conversation_id") or conv_id_seen
                    status_val = str(res.get("status") or "SUCCESS")
                    resp_text = str(res.get("response") or "")
                    res_err = str(res.get("error") or "")
                    final_duration = float(res.get("duration_seconds") or 0.0)
                    usage = res.get("usage") or {}
                    final_tokens = int(usage.get("total_tokens") or 0)

                    full_text = "".join(accumulated_text).strip() or resp_text.strip()
                    if status_val != "SUCCESS" and res_err:
                        error_msg = res_err

                    self._write_sse(
                        "done",
                        {
                            "conversationId": conv_id_seen or "",
                            "status": status_val,
                            "response": full_text,
                            "error": res_err,
                            "durationSeconds": final_duration,
                            "numTurns": int(res.get("num_turns") or 1),
                            "totalTokens": final_tokens,
                        },
                    )
                    break

        except Exception as exc:
            error_msg = str(exc)
            self._write_sse("error", {"message": error_msg, "needsAuth": False, "authUrl": ""})
        finally:
            self.state.unregister_device_socket(device_id, self.connection)
            with self.state.lock:
                self.state.running_sessions.discard(session_id)

            final_content = "".join(accumulated_text).strip()
            ordered_tools = [tool_calls_by_step[k] for k in sorted(tool_calls_by_step.keys())]
            if final_content or ordered_tools or error_msg:
                assistant_msg = {
                    "id": f"a-{uuid.uuid4().hex[:10]}",
                    "role": "assistant",
                    "content": final_content if final_content else (f"错误：{error_msg}" if error_msg else ""),
                    "thinking": "",
                    "toolCalls": ordered_tools,
                    "createdAt": now_ms(),
                    "model": active_model,
                    "durationSeconds": final_duration,
                    "totalTokens": final_tokens,
                    "isError": bool(error_msg and not final_content),
                }
                self.state.append_message(session_id, assistant_msg, agy_conv_id=conv_id_seen)


def create_server(config: BridgeConfig, state: Optional[BridgeState] = None) -> Tuple[ThreadingHTTPServer, BridgeState]:
    bridge_state = state or BridgeState(config)

    class BoundHandler(BridgeRequestHandler):
        pass

    BoundHandler.state = bridge_state
    ThreadingHTTPServer.allow_reuse_address = True
    server = ThreadingHTTPServer((config.host, config.port), BoundHandler)
    return server, bridge_state


def main() -> None:
    parser = argparse.ArgumentParser(description="Antigravity Mobile Desktop Bridge Server")
    parser.add_argument("--host", default=None, help="Bind address (default from config.json, 0.0.0.0)")
    parser.add_argument("--port", type=int, default=None, help="Bind port (default 8765)")
    parser.add_argument("--no-qr", action="store_true", help="Do not print ASCII QR code to terminal")
    parser.add_argument("--public", action="store_true", help="Start Cloudflare Quick Tunnel for public HTTPS access")
    parser.add_argument("--async-tunnel", action="store_true", help="Start HTTP server immediately while Cloudflare tunnel connects in background")
    parser.add_argument("--tunnel-token", default="", help="Optional Cloudflare Named Tunnel token for permanent custom domain")
    args = parser.parse_args()

    cfg = BridgeConfig.load_or_create()
    if args.host:
        cfg.host = args.host
    if args.port:
        cfg.port = args.port
    cfg.save()

    server, state = create_server(cfg)
    primary_ip = detect_primary_lan_ip()
    lan_url = f"http://{primary_ip}:{cfg.port}"
    pair_page = f"http://127.0.0.1:{cfg.port}/pair"

    public_url = ""
    effective_tunnel_token = args.tunnel_token or cfg.cloudflare_tunnel_token
    if args.public or effective_tunnel_token:
        tm = CloudflareTunnelManager(port=cfg.port, tunnel_token=effective_tunnel_token)
        state.tunnel_manager = tm
        print("正在建立 Cloudflare 单通道 HTTPS/WSS 公网隧道，请稍候...", flush=True)
        wait_sec = 0.0 if args.async_tunnel else 20.0
        public_url = tm.start(wait_seconds=wait_sec) or ""
        if public_url:
            print(f"Cloudflare 单通道公网隧道已就绪：{public_url}", flush=True)
            print(f"LiteDesk 复用公网信令 WSS：{public_url.replace('https://', 'wss://')}/ws/litedesk", flush=True)
        elif tm.last_error:
            print(f"[提示] {tm.status} ({tm.last_error})", flush=True)

    effective_url = public_url or cfg.custom_public_url or lan_url
    pair_uri = "antigravity://pair?" + urllib.parse.urlencode(
        {"url": effective_url, "token": cfg.token, "name": socket.gethostname()}
    )

    agy_ok, agy_msg = state.check_agy_auth(force=True)

    print("=" * 62)
    print(f"  Antigravity Mobile Bridge v{BRIDGE_VERSION} 已启动")
    print("=" * 62)
    if public_url:
        print(f"  公网 HTTPS : {public_url}")
    print(f"  局域网地址 : {lan_url}")
    print(f"  本机配对页 : {pair_page}")
    print(f"  访问令牌   : {cfg.token}")
    print(f"  一键配对码 : {pair_uri}")
    print(f"  默认工作区 : {cfg.default_workspace}")
    print(f"  agy 引擎   : {'就绪' if agy_ok else '待登录'} ({agy_msg})")
    print(f"  桌面日志   : {'已连接' if Path(cfg.brain_dir).is_dir() else '未找到'} ({cfg.brain_dir})")
    print("=" * 62)
    if not args.no_qr:
        print("  使用手机端 Antigravity App 扫码配对：\n")
        print_terminal_qr(pair_uri)
        print()

    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\n正在关闭 Antigravity Bridge...")
    finally:
        state.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
