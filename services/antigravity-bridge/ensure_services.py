#!/usr/bin/env python3
"""
LiteDesk Remote Desktop & Cloud VPS Sync Service Controller (v3.0.0).
Zero agy-bridge / zero frpc dependencies:
  - Manages local LiteDesk host (`litedesk-host.exe` or elevated `LiteDeskService`)
    and local `litedesk-server.exe` (LAN mode only).
  - Syncs LiteDesk remote desktop credentials directly to the 24/7 Cloud VPS OTA service
    (`http://<vps_host>:8765/api/admin/remote-desktop`) so mobile pairing & OTA updates
    stay available 24/7 without running agy-bridge or frpc on the PC.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import io
import json
import os
import re
import secrets
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Dict, Iterator, Optional

if os.name == "nt":
    import msvcrt

BRIDGE_DIR = Path(__file__).resolve().parent
DATA_DIR = BRIDGE_DIR / "data"
CONFIG_PATH = DATA_DIR / "config.json"
VPS_CONFIG_PATH = DATA_DIR / "vps-config.json"
LITEDESK_DIR = DATA_DIR / "litedesk"
LITEDESK_CERTS_DIR = LITEDESK_DIR / "certs"
LITEDESK_CERT_PATH = LITEDESK_CERTS_DIR / "server.crt"
LITEDESK_CREDS_PATH = LITEDESK_DIR / "credentials.json"
LITEDESK_SERVER_TOML = LITEDESK_DIR / "server.toml"
LITEDESK_HOST_TOML = LITEDESK_DIR / "host.toml"
LITEDESK_RUNTIME_PATH = DATA_DIR / "litedesk-runtime.json"
LOCK_PATH = DATA_DIR / "services.lock"
ELEVATED_LOG_PATH = DATA_DIR / "elevated-service.log"

REMOTE_CONTROL_DIR = Path(os.environ.get("REMOTE_CONTROL_DIR") or str(Path(__file__).resolve().parents[2]))
LITEDESK_SERVER_EXE = REMOTE_CONTROL_DIR / "target" / "release" / "litedesk-server.exe"
LITEDESK_HOST_EXE = REMOTE_CONTROL_DIR / "target" / "release" / "litedesk-host.exe"
LITEDESK_HOST_BUNDLE_EXE = REMOTE_CONTROL_DIR / "target-host-bundle" / "release" / "litedesk-host.exe"
LITEDESK_SERVICE_EXE = REMOTE_CONTROL_DIR / "target" / "release" / "litedesk-service.exe"
LITEDESK_SERVICE_NAME = "LiteDeskService"
INSTALL_ELEVATED_PS1 = BRIDGE_DIR / "install-elevated-service.ps1"

LITEDESK_INPUT_POLICY_PATH = LITEDESK_DIR / "input-policy.json"
LITEDESK_RUNTIME_STATE_PATH = LITEDESK_DIR / "host-runtime-state.json"
LITEDESK_ACTIONS_DIR = LITEDESK_DIR / "host-actions"
LITEDESK_FILE_SCOPE_PATH = LITEDESK_DIR / "host-file-scope.json"
LITEDESK_HISTORY_PATH = LITEDESK_DIR / "host-session-history.json"

DEFAULT_CLOUD_OTA_PORT = 8765
DEFAULT_LITEDESK_PORT = 9443
DEFAULT_DEVICE_ID = os.environ.get("LITEDESK_DEVICE_ID") or "pc-main"

# Windows windowless process group flags (CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
WIN_DETACHED_FLAGS = (0x08000000 | 0x00000200) if os.name == "nt" else 0


@contextmanager
def file_lock(timeout_sec: float = 15.0) -> Iterator[None]:
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    f = open(LOCK_PATH, "a+b")
    f.seek(0)
    if f.tell() == 0 and os.path.getsize(LOCK_PATH) == 0:
        f.write(b"0")
        f.flush()
    deadline = time.time() + timeout_sec
    acquired = False
    try:
        while True:
            try:
                f.seek(0)
                if os.name == "nt":
                    msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
                acquired = True
                break
            except OSError:
                if time.time() >= deadline:
                    break
                time.sleep(0.15)
        yield
    finally:
        if acquired and os.name == "nt":
            try:
                f.seek(0)
                msvcrt.locking(f.fileno(), msvcrt.LK_UNLCK, 1)
            except OSError:
                pass
        try:
            f.close()
        except Exception:
            pass


def _is_ignored_virtual_ip(ip: str) -> bool:
    return (
        not ip
        or ip.startswith("127.")
        or ip.startswith("169.254.")
        or ip.startswith("198.18.")
        or ip.startswith("198.19.")
        or ip.startswith("0.")
    )


def _lan_ip_priority(ip: str) -> tuple:
    is_gw = ip.endswith(".1")
    if ip.startswith("192.168."):
        return (0 if not is_gw else 3, ip)
    if ip.startswith("10."):
        return (1 if not is_gw else 4, ip)
    if ip.startswith("172."):
        parts = ip.split(".")
        if len(parts) == 4 and parts[1].isdigit() and 16 <= int(parts[1]) <= 31:
            return (2 if not is_gw else 5, ip)
    return (6, ip)


def detect_primary_lan_ip() -> str:
    candidates = []
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            s.connect(("8.8.8.8", 80))
            ip = s.getsockname()[0]
            if not _is_ignored_virtual_ip(ip):
                candidates.append(ip)
        finally:
            s.close()
    except Exception:
        pass
    try:
        for info in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
            ip = info[4][0]
            if not _is_ignored_virtual_ip(ip) and ip not in candidates:
                candidates.append(ip)
    except Exception:
        pass
    if not candidates:
        return "127.0.0.1"
    candidates.sort(key=_lan_ip_priority)
    return candidates[0]


def is_process_running(exe_name: str) -> bool:
    try:
        if os.name == "nt":
            proc = subprocess.run(
                ["tasklist", "/FI", f"IMAGENAME eq {exe_name}", "/NH"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=3,
                creationflags=0x08000000,
            )
            return exe_name.lower() in (proc.stdout or "").lower()
    except Exception:
        pass
    return False


def get_litedesk_service_status() -> Dict[str, Any]:
    info: Dict[str, Any] = {
        "serviceName": LITEDESK_SERVICE_NAME,
        "installed": False,
        "running": False,
        "state": "NOT_INSTALLED",
        "serviceExeAvailable": LITEDESK_SERVICE_EXE.is_file(),
        "scriptPath": str(INSTALL_ELEVATED_PS1),
    }
    if os.name != "nt":
        return info
    try:
        proc = subprocess.run(
            ["sc", "query", LITEDESK_SERVICE_NAME],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=3,
            creationflags=0x08000000,
        )
        out = proc.stdout or ""
        if proc.returncode == 0 and LITEDESK_SERVICE_NAME.lower() in out.lower():
            info["installed"] = True
            upper = out.upper()
            if "RUNNING" in upper:
                info["running"] = True
                info["state"] = "RUNNING"
            elif "START_PENDING" in upper:
                info["state"] = "START_PENDING"
            elif "STOP_PENDING" in upper:
                info["state"] = "STOP_PENDING"
            elif "STOPPED" in upper:
                info["state"] = "STOPPED"
            else:
                info["state"] = "UNKNOWN"
    except Exception:
        pass
    return info


def _read_json_safe(path: Path) -> Dict[str, Any]:
    if not path.is_file():
        return {}
    try:
        raw = json.loads(path.read_text(encoding="utf-8-sig"))
        return raw if isinstance(raw, dict) else {}
    except Exception:
        return {}


def get_cloud_token() -> str:
    cfg = _read_json_safe(CONFIG_PATH)
    return str(cfg.get("token") or "").strip()


def http_json(
    url: str,
    method: str = "GET",
    headers: Optional[Dict[str, str]] = None,
    body: Optional[Dict[str, Any]] = None,
    timeout: float = 2.5,
) -> Optional[Dict[str, Any]]:
    req_headers = dict(headers or {})
    data = None
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        req_headers.setdefault("Content-Type", "application/json; charset=utf-8")
    req = urllib.request.Request(url, data=data, headers=req_headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except Exception:
        return None


def random_alnum(length: int) -> str:
    alphabet = "abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789"
    return "".join(secrets.choice(alphabet) for _ in range(length))


def compute_pem_sha256_colon(pem_path: Path) -> str:
    pem = pem_path.read_text(encoding="utf-8")
    m = re.search(r"-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----", pem, re.DOTALL)
    if not m:
        raise RuntimeError(f"Invalid PEM certificate: {pem_path}")
    der = base64.b64decode(re.sub(r"\s+", "", m.group(1)))
    hex_str = hashlib.sha256(der).hexdigest().upper()
    return ":".join(hex_str[i:i + 2] for i in range(0, len(hex_str), 2))


def spawn_detached(cmd: list, cwd: Path, log_path: Path) -> int:
    log_path.parent.mkdir(parents=True, exist_ok=True)
    log_file = open(log_path, "ab")
    env = dict(os.environ)
    env["PYTHONIOENCODING"] = "utf-8"
    env["PYTHONUTF8"] = "1"
    try:
        proc = subprocess.Popen(
            cmd,
            cwd=str(cwd),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=log_file,
            stderr=subprocess.STDOUT,
            creationflags=WIN_DETACHED_FLAGS,
            close_fds=True,
        )
        return proc.pid
    finally:
        log_file.close()


def _stop_process_by_name(exe_name: str) -> None:
    if os.name == "nt":
        proc_name = exe_name[:-4] if exe_name.lower().endswith(".exe") else exe_name
        subprocess.run(
            [
                "powershell.exe",
                "-NoProfile",
                "-Command",
                f"Stop-Process -Name '{proc_name}' -Force -ErrorAction SilentlyContinue",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            creationflags=0x08000000,
        )


def load_vps_config() -> Optional[Dict[str, Any]]:
    raw = _read_json_safe(VPS_CONFIG_PATH)
    if raw.get("enabled") and raw.get("host"):
        return raw
    return None


def get_cloud_ota_url(vps: Optional[Dict[str, Any]] = None) -> str:
    v = vps if vps is not None else load_vps_config()
    if not v or not v.get("host"):
        return ""
    host = str(v["host"]).strip()
    port = int(v.get("bridgePublicPort") or DEFAULT_CLOUD_OTA_PORT)
    return f"http://{host}:{port}"


def sync_remote_desktop_to_vps(runtime_obj: Dict[str, Any], vps: Optional[Dict[str, Any]] = None) -> bool:
    ota_url = get_cloud_ota_url(vps)
    token = get_cloud_token()
    if not ota_url or not token:
        return False
    payload = dict(runtime_obj)
    payload["hostname"] = socket.gethostname()
    res = http_json(
        f"{ota_url}/api/admin/remote-desktop",
        method="POST",
        headers={"Authorization": f"Bearer {token}"},
        body=payload,
        timeout=4.0,
    )
    return bool(res and res.get("ok"))


def probe_cloud_ota_status(vps: Optional[Dict[str, Any]] = None) -> Dict[str, Any]:
    ota_url = get_cloud_ota_url(vps)
    if not ota_url:
        return {
            "enabled": False,
            "online": False,
            "url": "",
            "version": "",
            "litedeskServerRunning": False,
            "litedeskHostOnline": False,
            "androidLatestVersion": "",
            "pcLatestVersion": "",
        }
    health = http_json(f"{ota_url}/api/health", timeout=2.5)
    online = bool(health and health.get("ok"))
    android_ver = ""
    pc_ver = ""
    if online:
        tok = get_cloud_token()
        if tok:
            hdrs = {"Authorization": f"Bearer {tok}"}
            a_meta = http_json(f"{ota_url}/api/app/latest", headers=hdrs, timeout=2.5)
            p_meta = http_json(f"{ota_url}/api/litedesk-pc/latest", headers=hdrs, timeout=2.5)
            if a_meta and a_meta.get("available"):
                android_ver = str(a_meta.get("versionName") or "")
            if p_meta and p_meta.get("available"):
                pc_ver = str(p_meta.get("versionName") or "")
    return {
        "enabled": True,
        "online": online,
        "url": ota_url,
        "version": str((health or {}).get("version") or ""),
        "litedeskServerRunning": bool((health or {}).get("litedeskServerRunning", False)),
        "litedeskHostOnline": bool((health or {}).get("litedeskHostOnline", False)),
        "androidLatestVersion": android_ver,
        "pcLatestVersion": pc_ver,
    }


def ensure_litedesk(port: int = DEFAULT_LITEDESK_PORT) -> Dict[str, Any]:
    if not LITEDESK_HOST_EXE.is_file():
        return {"available": False, "reason": f"未找到 LiteDesk 编译产物 ({REMOTE_CONTROL_DIR})"}

    LITEDESK_CERTS_DIR.mkdir(parents=True, exist_ok=True)

    if LITEDESK_CREDS_PATH.is_file():
        creds = _read_json_safe(LITEDESK_CREDS_PATH)
        device_id = str(creds.get("deviceId") or DEFAULT_DEVICE_ID)
        password = str(creds.get("password") or random_alnum(10))
        server_token = str(creds.get("serverToken") or random_alnum(24))
    else:
        device_id = DEFAULT_DEVICE_ID
        password = random_alnum(10)
        server_token = random_alnum(24)
        LITEDESK_CREDS_PATH.write_text(
            json.dumps(
                {"deviceId": device_id, "password": password, "serverToken": server_token},
                ensure_ascii=False,
                indent=2,
            ),
            encoding="utf-8",
        )

    lan_ip = detect_primary_lan_ip()
    vps = load_vps_config()
    svc_status = get_litedesk_service_status()
    elevated_running = bool(svc_status.get("running"))
    host_running = elevated_running or is_process_running("litedesk-host.exe")

    if vps:
        vps_host = str(vps["host"]).strip()
        vps_ld_port = int(vps.get("litedeskPort") or port)
        vps_server_token = str(vps.get("litedeskServerToken") or "").strip()
        vps_cert_fp = str(vps.get("litedeskCertFingerprint") or "").strip()
        vps_wss = f"wss://{vps_host}:{vps_ld_port}"

        started_host = False
        if not host_running and not elevated_running:
            _try_sync_host_binary_when_stopped()
            spawn_detached(
                [
                    str(LITEDESK_HOST_EXE),
                    "--config", str(LITEDESK_HOST_TOML),
                    "--server", vps_wss,
                    "--server-token", vps_server_token,
                    "--cert-fingerprint", vps_cert_fp,
                    "--device-id", device_id,
                    "--password", password,
                ],
                cwd=LITEDESK_DIR,
                log_path=LITEDESK_DIR / "host.log",
            )
            started_host = True

        runtime_obj = {
            "serverUrl": vps_wss,
            "publicServerUrl": vps_wss,
            "deviceId": device_id,
            "password": password,
            "serverToken": vps_server_token,
            "certFingerprint": vps_cert_fp,
            "insecureTls": False,
            "vpsMode": True,
            "elevatedService": elevated_running,
            "updatedAt": int(time.time() * 1000),
        }
        LITEDESK_RUNTIME_PATH.write_text(json.dumps(runtime_obj, ensure_ascii=False, indent=2), encoding="utf-8")
        synced_cloud = sync_remote_desktop_to_vps(runtime_obj, vps=vps)
        return {
            "available": True,
            "vpsMode": True,
            "elevatedService": elevated_running,
            "startedServer": False,
            "startedHost": started_host,
            "reused": not started_host,
            "cloudSynced": synced_cloud,
            "deviceId": device_id,
            "serverUrl": vps_wss,
        }

    if not LITEDESK_SERVER_EXE.is_file():
        return {"available": False, "reason": f"未找到本地 litedesk-server.exe: {LITEDESK_SERVER_EXE}"}

    server_running = is_process_running("litedesk-server.exe")
    started_server = False
    started_host = False

    if not server_running:
        server_toml = (
            f'listen = "0.0.0.0:{port}"\n'
            f'public_host = "{lan_ip}"\n'
            f'server_token = "{server_token}"\n'
            'plain_ws = false\n'
            'cert_path = "certs/server.crt"\n'
            'key_path = "certs/server.key"\n'
            'stun_urls = ["stun:stun.miwifi.com:3478", "stun:stun.qq.com:3478"]\n'
        )
        LITEDESK_SERVER_TOML.write_text(server_toml, encoding="utf-8")
        spawn_detached(
            [str(LITEDESK_SERVER_EXE), "--config", str(LITEDESK_SERVER_TOML)],
            cwd=LITEDESK_DIR,
            log_path=LITEDESK_DIR / "server.log",
        )
        started_server = True
        deadline = time.time() + 10.0
        while not LITEDESK_CERT_PATH.is_file() and time.time() < deadline:
            time.sleep(0.2)

    if not LITEDESK_CERT_PATH.is_file():
        return {"available": False, "reason": "等待生成 LiteDesk TLS 证书超时"}

    fingerprint = compute_pem_sha256_colon(LITEDESK_CERT_PATH)

    if not host_running:
        time.sleep(0.35 if started_server else 0.05)
        spawn_detached(
            [
                str(LITEDESK_HOST_EXE),
                "--config", str(LITEDESK_HOST_TOML),
                "--server", f"wss://127.0.0.1:{port}",
                "--server-token", server_token,
                "--cert-fingerprint", fingerprint,
                "--device-id", device_id,
                "--password", password,
            ],
            cwd=LITEDESK_DIR,
            log_path=LITEDESK_DIR / "host.log",
        )
        started_host = True

    runtime_obj = {
        "serverUrl": f"wss://{lan_ip}:{port}",
        "publicServerUrl": "",
        "deviceId": device_id,
        "password": password,
        "serverToken": server_token,
        "certFingerprint": fingerprint,
        "insecureTls": False,
        "vpsMode": False,
        "updatedAt": int(time.time() * 1000),
    }
    LITEDESK_RUNTIME_PATH.write_text(json.dumps(runtime_obj, ensure_ascii=False, indent=2), encoding="utf-8")

    return {
        "available": True,
        "vpsMode": False,
        "startedServer": started_server,
        "startedHost": started_host,
        "reused": (not started_server and not started_host),
        "deviceId": device_id,
        "lanServerUrl": f"wss://{lan_ip}:{port}",
    }


def get_full_status() -> Dict[str, Any]:
    vps = load_vps_config()
    vps_enabled = bool(vps)
    svc_status = get_litedesk_service_status()
    host_running = bool(svc_status.get("running")) or is_process_running("litedesk-host.exe")
    server_running = is_process_running("litedesk-server.exe")
    cloud_ota = probe_cloud_ota_status(vps)
    runtime = _read_json_safe(LITEDESK_RUNTIME_PATH)
    token = get_cloud_token()
    hostname = socket.gethostname()
    primary_url = cloud_ota["url"]
    pair_uri = (
        "antigravity://pair?"
        + urllib.parse.urlencode({"url": primary_url, "token": token, "name": hostname})
        if (primary_url and token)
        else ""
    )

    return {
        "mode": "vps" if vps_enabled else "local",
        "hostname": hostname,
        "cloudOta": cloud_ota,
        "pairUri": pair_uri,
        "remoteDesktop": {
            "available": bool(runtime.get("deviceId") and runtime.get("serverUrl")),
            "vpsMode": vps_enabled,
            "serverUrl": str(runtime.get("serverUrl") or ""),
            "deviceId": str(runtime.get("deviceId") or DEFAULT_DEVICE_ID),
            "hostRunning": host_running,
            "serverRunning": cloud_ota["litedeskServerRunning"] if vps_enabled else server_running,
            "elevatedServiceRunning": bool(svc_status.get("running")),
        },
    }


def ensure_all(enable_public: bool = True, enable_litedesk: bool = True) -> Dict[str, Any]:
    _ = enable_public
    with file_lock():
        ld_res = ensure_litedesk() if enable_litedesk else {"skipped": True}
    return {"action": "ensure", "litedesk": ld_res, "status": get_full_status()}


def stop_all() -> Dict[str, Any]:
    with file_lock():
        if os.name == "nt":
            for exe in ("frpc.exe", "litedesk-host.exe", "litedesk-server.exe"):
                _stop_process_by_name(exe)
    return {"action": "stop", "status": get_full_status()}


def read_log_tail(path: Path, max_lines: int = 40) -> str:
    if not path.is_file():
        return ""
    try:
        raw = path.read_bytes()
        if len(raw) > 32768:
            raw = raw[-32768:]
        text = raw.decode("utf-8", errors="replace")
        lines = text.splitlines()
        return "\n".join(lines[-max_lines:])
    except Exception as exc:
        return f"(读取日志失败: {exc})"


def generate_qr_svg(content: str) -> str:
    if not content:
        return ""
    try:
        import qrcode  # type: ignore
        import qrcode.image.svg  # type: ignore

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
    except Exception:
        return ""


def read_service_logs(service: str, lines: int = 45) -> Dict[str, Any]:
    mapping = {
        "litedesk_host": LITEDESK_DIR / "host.log",
        "litedesk_server": LITEDESK_DIR / "server.log",
        "elevated_service": ELEVATED_LOG_PATH,
    }
    target = mapping.get(service, LITEDESK_DIR / "host.log")
    return {
        "service": service,
        "path": str(target),
        "exists": target.is_file(),
        "content": read_log_tail(target, max_lines=max(5, min(lines, 120))),
    }


def _file_sha256_fast(path: Path) -> str:
    if not path.is_file():
        return ""
    h = hashlib.sha256()
    try:
        with open(path, "rb") as f:
            while True:
                chunk = f.read(256 * 1024)
                if not chunk:
                    break
                h.update(chunk)
        return h.hexdigest()
    except Exception:
        return ""


def check_host_core_sync_status() -> Dict[str, Any]:
    bundle_ok = LITEDESK_HOST_BUNDLE_EXE.is_file()
    live_ok = LITEDESK_HOST_EXE.is_file()
    bundle_size = LITEDESK_HOST_BUNDLE_EXE.stat().st_size if bundle_ok else 0
    live_size = LITEDESK_HOST_EXE.stat().st_size if live_ok else 0
    up_to_date = True
    if bundle_ok and live_ok:
        if bundle_size != live_size:
            up_to_date = False
        else:
            up_to_date = _file_sha256_fast(LITEDESK_HOST_BUNDLE_EXE) == _file_sha256_fast(LITEDESK_HOST_EXE)
    elif bundle_ok and not live_ok:
        up_to_date = False
    return {
        "bundleAvailable": bundle_ok,
        "liveAvailable": live_ok,
        "upToDate": up_to_date,
        "bundleSizeBytes": bundle_size,
        "liveSizeBytes": live_size,
    }


def _try_sync_host_binary_when_stopped() -> bool:
    if not LITEDESK_HOST_BUNDLE_EXE.is_file():
        return False
    try:
        LITEDESK_HOST_EXE.parent.mkdir(parents=True, exist_ok=True)
        import shutil as _shutil
        _shutil.copy2(str(LITEDESK_HOST_BUNDLE_EXE), str(LITEDESK_HOST_EXE))
        return True
    except Exception:
        return False


def _default_host_receive_dir() -> str:
    home = os.environ.get("USERPROFILE") or str(Path.home())
    return str(Path(home) / "Downloads" / "LiteDeskReceived")


def _atomic_write_json(path: Path, obj: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    raw = json.dumps(obj, ensure_ascii=False, indent=2)
    tmp.write_text(raw, encoding="utf-8")
    try:
        tmp.replace(path)
    except Exception:
        path.write_text(raw, encoding="utf-8")
        try:
            tmp.unlink()
        except Exception:
            pass


def _encode_invite_perm_mask(role: str, perms: Optional[Dict[str, Any]] = None) -> str:
    is_viewer = str(role).lower() == "viewer"
    p = perms if isinstance(perms, dict) else {}
    code = "v"
    if not is_viewer:
        if p.get("mouse", True):
            code += "m"
        if p.get("keyboard", True):
            code += "k"
    if p.get("clipboard", False):
        code += "c"
    if p.get("audio", False):
        code += "a"
    if p.get("fileTransfer", False):
        code += "f"
    if not is_viewer and p.get("admin", False):
        code += "x"
    return code


def _build_invite_uri(
    server_url: str,
    device_id: str,
    invite_token: str,
    role: str,
    cert_fingerprint: str = "",
    server_token: str = "",
    permissions: Optional[Dict[str, Any]] = None,
    expires_at_ms: int = 0,
) -> str:
    params: Dict[str, str] = {
        "v": "1",
        "d": device_id.strip(),
        "i": invite_token.strip(),
        "s": server_url.strip(),
        "r": "viewer" if str(role).lower() == "viewer" else "controller",
        "p": _encode_invite_perm_mask(role, permissions),
        "n": device_id.strip(),
    }
    if expires_at_ms and expires_at_ms > 0:
        params["exp"] = str(int(expires_at_ms))
    if cert_fingerprint.strip():
        params["fp"] = cert_fingerprint.strip()
    if server_token.strip():
        params["st"] = server_token.strip()
    return "litedesk://invite?" + urllib.parse.urlencode(params)


def load_host_runtime_snapshot(
    server_url: str,
    device_id: str,
    cert_fingerprint: str,
    server_token: str,
) -> Dict[str, Any]:
    policy_raw = _read_json_safe(LITEDESK_INPUT_POLICY_PATH)
    input_policy = {
        "disableRemoteMouse": bool(policy_raw.get("disableRemoteMouse", False)),
        "disableRemoteKeyboard": bool(policy_raw.get("disableRemoteKeyboard", False)),
        "allowMultiClient": bool(policy_raw.get("allowMultiClient", True)),
        "maxClients": int(policy_raw.get("maxClients", 4) or 4),
        "requireApproval": bool(policy_raw.get("requireApproval", False)),
        "multiControllerCollab": bool(policy_raw.get("multiControllerCollab", False)),
        "resumeWindowSecs": max(60, min(300, int(policy_raw.get("resumeWindowSecs", 240) or 240))),
    }

    rt = _read_json_safe(LITEDESK_RUNTIME_STATE_PATH)
    file_scope = rt.get("fileScope")
    rt_recv = str(file_scope.get("receiveDir") or "") if isinstance(file_scope, dict) else ""
    if (
        not isinstance(file_scope, dict)
        or "receiveDir" not in file_scope
        or "systemprofile" in rt_recv.lower()
    ):
        disk_scope = _read_json_safe(LITEDESK_FILE_SCOPE_PATH)
        disk_recv = str(disk_scope.get("receiveDir") or "")
        effective_recv = (
            disk_recv
            if (disk_recv and "systemprofile" not in disk_recv.lower())
            else _default_host_receive_dir()
        )
        file_scope = {
            "receiveDir": effective_recv,
            "sharedEntries": disk_scope.get("sharedEntries") if isinstance(disk_scope.get("sharedEntries"), list) else [],
        }

    history = rt.get("recentHistory")
    if not isinstance(history, list):
        try:
            raw_hist = json.loads(LITEDESK_HISTORY_PATH.read_text(encoding="utf-8-sig")) if LITEDESK_HISTORY_PATH.is_file() else []
            history = raw_hist[:50] if isinstance(raw_hist, list) else []
        except Exception:
            history = []

    raw_invites = rt.get("activeInvites") if isinstance(rt.get("activeInvites"), list) else []
    enriched_invites = []
    for inv in raw_invites:
        if not isinstance(inv, dict):
            continue
        item = dict(inv)
        tok = str(item.get("inviteToken") or "")
        uri = _build_invite_uri(
            server_url=server_url,
            device_id=device_id,
            invite_token=tok,
            role=str(item.get("role") or "controller"),
            cert_fingerprint=cert_fingerprint,
            server_token=server_token,
            permissions=item.get("permissions") if isinstance(item.get("permissions"), dict) else None,
            expires_at_ms=int(item.get("expiresAtMs") or 0),
        ) if tok else ""
        item["inviteUri"] = uri
        item["qrSvg"] = generate_qr_svg(uri) if uri else ""
        enriched_invites.append(item)

    return {
        "updatedAtMs": int(rt.get("updatedAtMs") or 0),
        "hostPid": int(rt.get("hostPid") or 0),
        "inputPolicy": input_policy,
        "inputPaused": bool(rt.get("inputPaused", False)),
        "pendingRequests": rt.get("pendingRequests") if isinstance(rt.get("pendingRequests"), list) else [],
        "activeSessions": rt.get("activeSessions") if isinstance(rt.get("activeSessions"), list) else [],
        "activeInvites": enriched_invites,
        "trustedDevices": rt.get("trustedDevices") if isinstance(rt.get("trustedDevices"), list) else [],
        "fileScope": file_scope,
        "recentHistory": history,
    }


def _drop_host_action(payload: Dict[str, Any]) -> None:
    LITEDESK_ACTIONS_DIR.mkdir(parents=True, exist_ok=True)
    fname = f"{int(time.time() * 1000)}_{secrets.token_hex(4)}.json"
    _atomic_write_json(LITEDESK_ACTIONS_DIR / fname, payload)


def update_host_input_policy(args: Dict[str, Any]) -> Dict[str, Any]:
    prev = _read_json_safe(LITEDESK_INPUT_POLICY_PATH)
    next_policy = {
        "disableRemoteMouse": bool(args.get("disableRemoteMouse", prev.get("disableRemoteMouse", False))),
        "disableRemoteKeyboard": bool(args.get("disableRemoteKeyboard", prev.get("disableRemoteKeyboard", False))),
        "allowMultiClient": bool(args.get("allowMultiClient", prev.get("allowMultiClient", True))),
        "maxClients": max(1, min(8, int(args.get("maxClients", prev.get("maxClients", 4)) or 4))),
        "requireApproval": bool(args.get("requireApproval", prev.get("requireApproval", False))),
        "multiControllerCollab": bool(args.get("multiControllerCollab", prev.get("multiControllerCollab", False))),
        "resumeWindowSecs": max(60, min(300, int(args.get("resumeWindowSecs", prev.get("resumeWindowSecs", 240)) or 240))),
    }
    _atomic_write_json(LITEDESK_INPUT_POLICY_PATH, next_policy)
    time.sleep(0.32)
    return get_dashboard_state()


def dispatch_host_ipc_action(args: Dict[str, Any]) -> Dict[str, Any]:
    act = str(args.get("action") or "").strip()
    allowed = {
        "approve_session",
        "reject_session",
        "update_session_permissions",
        "deny_control_request",
        "kick_session",
        "kick_all_sessions",
        "set_input_paused",
        "create_invite",
        "revoke_invite",
        "trust_active_session",
        "rename_trusted_device",
        "update_trusted_device_policy",
        "remove_trusted_device",
        "clear_session_history",
    }
    if act not in allowed:
        raise ValueError(f"Unsupported host_action: {act}")
    if act == "clear_session_history":
        _atomic_write_json(LITEDESK_HISTORY_PATH, [])
    _drop_host_action(args)
    time.sleep(0.35)
    return get_dashboard_state()


def update_host_file_scope(receive_dir: str, shared_paths: list) -> Dict[str, Any]:
    recv = receive_dir.strip() or _default_host_receive_dir()
    entries = []
    seen = set()
    for raw in shared_paths:
        s = str(raw or "").strip()
        if not s:
            continue
        p = Path(s)
        if not p.exists():
            continue
        try:
            canon = str(p.resolve())
        except Exception:
            canon = str(p)
        low = canon.lower()
        if low in seen:
            continue
        seen.add(low)
        entry_id = "sh_" + hashlib.sha256(canon.encode("utf-8")).hexdigest()[:12]
        entries.append({
            "entryId": entry_id,
            "path": str(p),
            "isDir": p.is_dir(),
            "label": p.name or str(p),
        })
    scope_obj = {
        "receiveDir": recv,
        "sharedEntries": entries,
    }
    _atomic_write_json(LITEDESK_FILE_SCOPE_PATH, scope_obj)
    _drop_host_action({
        "action": "update_file_scope",
        "receiveDir": recv,
        "sharedPaths": [e["path"] for e in entries],
    })
    time.sleep(0.32)
    return get_dashboard_state()


def pick_native_windows_paths(mode: str = "folder", title: str = "选择路径") -> list:
    if os.name != "nt":
        return []
    safe_title = title.replace("'", "''")
    if mode == "files":
        ps_script = (
            "Add-Type -AssemblyName System.Windows.Forms; "
            "$dlg = New-Object System.Windows.Forms.OpenFileDialog; "
            f"$dlg.Title = '{safe_title}'; "
            "$dlg.Multiselect = $true; "
            "$dlg.Filter = '所有文件 (*.*)|*.*'; "
            "if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { "
            "  $dlg.FileNames | ConvertTo-Json -Compress "
            "}"
        )
    else:
        ps_script = (
            "Add-Type -AssemblyName System.Windows.Forms; "
            "$dlg = New-Object System.Windows.Forms.FolderBrowserDialog; "
            f"$dlg.Description = '{safe_title}'; "
            "$dlg.ShowNewFolderButton = $true; "
            "if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { "
            "  @($dlg.SelectedPath) | ConvertTo-Json -Compress "
            "}"
        )
    proc = subprocess.run(
        ["powershell.exe", "-NoProfile", "-STA", "-Command", ps_script],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
        creationflags=0x08000000,
    )
    out = (proc.stdout or "").strip()
    if not out:
        return []
    try:
        parsed = json.loads(out)
        if isinstance(parsed, str):
            return [parsed]
        if isinstance(parsed, list):
            return [str(x) for x in parsed if str(x).strip()]
    except Exception:
        pass
    return []


def open_local_folder(path_str: str) -> None:
    target = Path(path_str.strip() or _default_host_receive_dir())
    target.mkdir(parents=True, exist_ok=True)
    if os.name == "nt":
        subprocess.Popen(["explorer.exe", str(target)], creationflags=0x08000000)


def get_dashboard_state(qr_url_override: str = "") -> Dict[str, Any]:
    vps_raw = _read_json_safe(VPS_CONFIG_PATH)
    vps_enabled = bool(vps_raw.get("enabled") and vps_raw.get("host"))
    creds = _read_json_safe(LITEDESK_CREDS_PATH)
    runtime = _read_json_safe(LITEDESK_RUNTIME_PATH)
    cloud_ota = probe_cloud_ota_status(vps_raw if vps_enabled else None)

    public_url = cloud_ota["url"]
    candidate_urls = []
    if public_url:
        candidate_urls.append({
            "label": "云端 VPS 24/7 配对与更新地址",
            "url": public_url,
            "kind": "public",
        })

    chosen_url = qr_url_override.strip() or public_url
    token = get_cloud_token()
    hostname = socket.gethostname()
    pair_uri = (
        "antigravity://pair?"
        + urllib.parse.urlencode({"url": chosen_url, "token": token, "name": hostname})
        if (chosen_url and token)
        else ""
    )
    qr_svg = generate_qr_svg(pair_uri) if pair_uri else ""

    svc_status = get_litedesk_service_status()
    host_running = bool(svc_status.get("running")) or is_process_running("litedesk-host.exe")
    server_running = is_process_running("litedesk-server.exe")
    host_runtime = load_host_runtime_snapshot(
        server_url=str(runtime.get("serverUrl") or ""),
        device_id=str(runtime.get("deviceId") or creds.get("deviceId") or DEFAULT_DEVICE_ID),
        cert_fingerprint=str(runtime.get("certFingerprint") or ""),
        server_token=str(runtime.get("serverToken") or ""),
    )

    return {
        "timestamp": int(time.time() * 1000),
        "hostname": hostname,
        "mode": "vps" if vps_enabled else "local",
        "services": {
            "cloudOta": cloud_ota,
            "litedeskHost": {
                "running": host_running,
                "installed": LITEDESK_HOST_EXE.is_file(),
                "mode": "vps" if vps_enabled else "local",
                "serverUrl": str(
                    runtime.get("serverUrl")
                    or (
                        f"wss://{vps_raw['host']}:{int(vps_raw.get('litedeskPort') or DEFAULT_LITEDESK_PORT)}"
                        if vps_enabled
                        else f"wss://{detect_primary_lan_ip()}:{DEFAULT_LITEDESK_PORT}"
                    )
                ),
                "deviceId": str(runtime.get("deviceId") or creds.get("deviceId") or DEFAULT_DEVICE_ID),
                "elevatedService": svc_status,
                "coreSync": check_host_core_sync_status(),
            },
            "litedeskServer": {
                "running": cloud_ota["litedeskServerRunning"] if vps_enabled else server_running,
                "installed": LITEDESK_SERVER_EXE.is_file(),
                "required": not vps_enabled,
                "port": int(vps_raw.get("litedeskPort") or DEFAULT_LITEDESK_PORT),
            },
        },
        "hostRuntime": host_runtime,
        "pairing": {
            "selectedUrl": chosen_url,
            "publicUrl": public_url,
            "candidateUrls": candidate_urls,
            "token": token,
            "pairUri": pair_uri,
            "qrSvg": qr_svg,
        },
        "remoteDesktop": {
            "available": bool(runtime.get("deviceId") and runtime.get("serverUrl")),
            "vpsMode": vps_enabled,
            "serverUrl": str(runtime.get("serverUrl") or ""),
            "publicServerUrl": str(runtime.get("publicServerUrl") or ""),
            "deviceId": str(runtime.get("deviceId") or creds.get("deviceId") or DEFAULT_DEVICE_ID),
            "password": str(runtime.get("password") or creds.get("password") or ""),
            "serverToken": str(runtime.get("serverToken") or ""),
            "certFingerprint": str(runtime.get("certFingerprint") or ""),
            "hostRunning": host_running,
            "serverRunning": cloud_ota["litedeskServerRunning"] if vps_enabled else server_running,
            "elevatedServiceRunning": bool(svc_status.get("running")),
        },
        "config": {
            "vpsEnabled": vps_enabled,
            "vpsHost": str(vps_raw.get("host") or ""),
            "cloudOtaPort": int(vps_raw.get("bridgePublicPort") or DEFAULT_CLOUD_OTA_PORT),
            "litedeskPort": int(vps_raw.get("litedeskPort") or DEFAULT_LITEDESK_PORT),
            "litedeskServerToken": str(vps_raw.get("litedeskServerToken") or ""),
            "litedeskCertFingerprint": str(vps_raw.get("litedeskCertFingerprint") or ""),
            "deviceId": str(creds.get("deviceId") or DEFAULT_DEVICE_ID),
            "devicePassword": str(creds.get("password") or ""),
        },
    }


def control_service(service: str, action: str) -> Dict[str, Any]:
    service = service.strip().lower()
    action = action.strip().lower()
    if action not in ("start", "stop", "restart"):
        raise ValueError(f"Unsupported action: {action}")
    if service not in ("all", "litedesk_host", "litedesk_server"):
        raise ValueError(f"Unsupported service: {service}")

    with file_lock():
        vps = load_vps_config()

        if service == "all":
            svc_status = get_litedesk_service_status()
            if action in ("stop", "restart"):
                if not svc_status.get("running"):
                    _stop_process_by_name("litedesk-host.exe")
                _stop_process_by_name("litedesk-server.exe")
                time.sleep(0.3)
            if action in ("start", "restart"):
                ensure_litedesk()

        elif service == "litedesk_host":
            svc_status = get_litedesk_service_status()
            if svc_status.get("running") and action in ("stop", "restart"):
                raise RuntimeError("当前 litedesk-host 正由管理员系统服务 LiteDeskService 守护，请使用下方的「重启系统服务」或「卸载系统服务」按钮操作。")
            if action in ("stop", "restart"):
                _stop_process_by_name("litedesk-host.exe")
                time.sleep(0.3)
            if action in ("start", "restart"):
                ensure_litedesk()

        elif service == "litedesk_server":
            if action in ("stop", "restart"):
                _stop_process_by_name("litedesk-server.exe")
                time.sleep(0.3)
            if action in ("start", "restart"):
                if vps:
                    raise RuntimeError("当前处于自建 VPS 模式，信令服务器运行在云端 VPS，无需本地启动 litedesk-server")
                ensure_litedesk()

    state = get_dashboard_state()
    state["lastAction"] = f"{service}:{action}"
    return state


def update_connection_config(payload: Dict[str, Any]) -> Dict[str, Any]:
    with file_lock():
        DATA_DIR.mkdir(parents=True, exist_ok=True)
        LITEDESK_DIR.mkdir(parents=True, exist_ok=True)

        vps_prev = _read_json_safe(VPS_CONFIG_PATH)
        creds = _read_json_safe(LITEDESK_CREDS_PATH)

        vps_enabled = bool(payload.get("vpsEnabled", vps_prev.get("enabled", False)))
        vps_host = str(payload.get("vpsHost", vps_prev.get("host", ""))).strip()
        ota_port = int(
            payload.get("cloudOtaPort", payload.get("bridgePublicPort", vps_prev.get("bridgePublicPort", DEFAULT_CLOUD_OTA_PORT)))
            or DEFAULT_CLOUD_OTA_PORT
        )
        ld_port = int(payload.get("litedeskPort", vps_prev.get("litedeskPort", DEFAULT_LITEDESK_PORT)) or DEFAULT_LITEDESK_PORT)
        ld_token = str(payload.get("litedeskServerToken", vps_prev.get("litedeskServerToken", ""))).strip()
        ld_fp = str(payload.get("litedeskCertFingerprint", vps_prev.get("litedeskCertFingerprint", ""))).strip()

        vps_obj = {
            "enabled": vps_enabled and bool(vps_host),
            "host": vps_host,
            "bridgePublicPort": ota_port,
            "litedeskPort": ld_port,
            "litedeskServerToken": ld_token,
            "litedeskCertFingerprint": ld_fp,
        }
        VPS_CONFIG_PATH.write_text(json.dumps(vps_obj, ensure_ascii=False, indent=2), encoding="utf-8")

        new_dev_id = str(payload.get("deviceId", creds.get("deviceId", DEFAULT_DEVICE_ID))).strip() or DEFAULT_DEVICE_ID
        new_dev_pwd = str(payload.get("devicePassword", creds.get("password", ""))).strip()
        if not new_dev_pwd:
            new_dev_pwd = str(creds.get("password") or random_alnum(10))
        creds["deviceId"] = new_dev_id
        creds["password"] = new_dev_pwd
        if not creds.get("serverToken"):
            creds["serverToken"] = random_alnum(24)
        LITEDESK_CREDS_PATH.write_text(json.dumps(creds, ensure_ascii=False, indent=2), encoding="utf-8")

        apply_restart = bool(payload.get("applyAndRestart", True))
        if apply_restart:
            svc_status = get_litedesk_service_status()
            if not svc_status.get("running"):
                _stop_process_by_name("litedesk-host.exe")
            _stop_process_by_name("litedesk-server.exe")
            time.sleep(0.35)
            ensure_litedesk()

    state = get_dashboard_state()
    state["configSaved"] = True
    return state


def toggle_elevated_service(action: str = "install") -> Dict[str, Any]:
    act = (action or "install").strip().lower()
    if act not in ("install", "uninstall", "restart"):
        raise ValueError(f"Unsupported elevated service action: {act}")
    if os.name != "nt":
        raise RuntimeError("管理员系统服务仅支持 Windows。")
    if not LITEDESK_SERVICE_EXE.is_file():
        raise FileNotFoundError(f"未找到 litedesk-service.exe: {LITEDESK_SERVICE_EXE}")
    if not INSTALL_ELEVATED_PS1.is_file():
        raise FileNotFoundError(f"未找到安装脚本: {INSTALL_ELEVATED_PS1}")

    if act == "install" and not LITEDESK_HOST_TOML.is_file():
        ensure_litedesk()
        time.sleep(0.8)

    ps_exe = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
    if not os.path.isfile(ps_exe):
        ps_exe = "powershell.exe"

    extra = " -Uninstall" if act == "uninstall" else (" -Restart" if act == "restart" else "")
    arg_list = f'-NoProfile -ExecutionPolicy Bypass -File "{INSTALL_ELEVATED_PS1}"{extra}'
    cmd_str = (
        f"try {{ Start-Process -FilePath '{ps_exe}' -ArgumentList '{arg_list}' -Verb RunAs -WorkingDirectory '{BRIDGE_DIR}'; exit 0 }} "
        "catch { if ($_.Exception.NativeErrorCode -eq 1223) { exit 1223 } else { Write-Error $_; exit 1 } }"
    )
    proc = subprocess.run(
        [ps_exe, "-NoProfile", "-Command", cmd_str],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=20,
        creationflags=0x08000000,
    )
    if proc.returncode == 1223:
        return {
            "ok": False,
            "cancelled": True,
            "action": act,
            "message": "已取消 Windows 管理员权限确认 (UAC)",
            "elevatedService": get_litedesk_service_status(),
            "dashboard": get_dashboard_state(),
        }
    if proc.returncode != 0:
        raise RuntimeError(f"启动 Windows UAC 提权窗口失败: {(proc.stderr or proc.stdout).strip()}")

    deadline = time.time() + 10.0
    svc_status = get_litedesk_service_status()
    while time.time() < deadline:
        svc_status = get_litedesk_service_status()
        if act == "install" and svc_status.get("running"):
            break
        if act == "uninstall" and not svc_status.get("installed"):
            break
        if act == "restart" and svc_status.get("running"):
            time.sleep(1.2)
            svc_status = get_litedesk_service_status()
            break
        time.sleep(0.4)

    if act == "uninstall" and not svc_status.get("installed"):
        ensure_litedesk()

    if act == "install":
        msg = (
            "✅ 已开启管理员系统服务 (LiteDeskService)，现在可以正常控制任务管理器与管理员窗口！"
            if svc_status.get("running")
            else "已弹出 Windows 管理员授权窗口：若任务栏在闪烁请点开并选「是」，完成后点击右上角「刷新」。"
        )
    elif act == "uninstall":
        msg = (
            "✅ 已卸载管理员系统服务，并恢复普通权限被控端。"
            if not svc_status.get("installed")
            else "已发送卸载请求，请在管理员窗口完成后点击刷新。"
        )
    else:
        msg = "✅ 已重启 LiteDeskService 管理员系统服务。"

    return {
        "ok": True,
        "action": act,
        "message": msg,
        "elevatedService": svc_status,
        "dashboard": get_dashboard_state(),
    }


def dispatch_rpc(req: Dict[str, Any]) -> Dict[str, Any]:
    op = str(req.get("op") or "state").strip().lower()
    args = req.get("args") if isinstance(req.get("args"), dict) else {}

    if op == "state":
        qr_url = str(args.get("qrUrl") or "").strip()
        return {"ok": True, "data": get_dashboard_state(qr_url_override=qr_url)}
    if op == "control":
        svc = str(args.get("service") or "")
        act = str(args.get("action") or "")
        return {"ok": True, "data": control_service(svc, act)}
    if op == "elevated":
        act = str(args.get("action") or "install")
        return {"ok": True, "data": toggle_elevated_service(act)}
    if op == "update_config":
        return {"ok": True, "data": update_connection_config(args)}
    if op == "read_logs":
        svc = str(args.get("service") or "litedesk_host")
        lines = int(args.get("lines") or 60)
        return {"ok": True, "data": read_service_logs(svc, lines=lines)}
    if op == "sync_cloud":
        runtime = _read_json_safe(LITEDESK_RUNTIME_PATH)
        ok = sync_remote_desktop_to_vps(runtime)
        return {
            "ok": ok,
            "data": {
                "ok": ok,
                "message": "已同步最新 LiteDesk 远程控制配置到云服务器" if ok else "同步到云服务器失败，请检查 VPS 网络连接",
                "dashboard": get_dashboard_state(),
            },
        }
    if op == "set_input_policy":
        return {"ok": True, "data": update_host_input_policy(args)}
    if op == "host_action":
        return {"ok": True, "data": dispatch_host_ipc_action(args)}
    if op == "update_file_scope":
        recv_dir = str(args.get("receiveDir") or "")
        shared = args.get("sharedPaths") if isinstance(args.get("sharedPaths"), list) else []
        return {"ok": True, "data": update_host_file_scope(recv_dir, [str(x) for x in shared])}
    if op == "pick_path":
        mode = str(args.get("mode") or "folder")
        title = str(args.get("title") or "选择路径")
        return {"ok": True, "data": {"paths": pick_native_windows_paths(mode, title)}}
    if op == "open_folder":
        target = str(args.get("path") or "")
        open_local_folder(target)
        return {"ok": True, "data": {"ok": True}}
    raise ValueError(f"Unsupported rpc op: {op}")


def main() -> None:
    parser = argparse.ArgumentParser(description="LiteDesk Remote Desktop & Cloud VPS Controller")
    parser.add_argument("action", choices=["ensure", "status", "stop", "rpc"])
    parser.add_argument("--no-public", action="store_true")
    parser.add_argument("--no-litedesk", action="store_true")
    args = parser.parse_args()

    try:
        sys.stdin.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
        sys.stdout.reconfigure(encoding="utf-8")  # type: ignore[attr-defined]
    except Exception:
        pass

    if args.action == "ensure":
        out = ensure_all(enable_public=not args.no_public, enable_litedesk=not args.no_litedesk)
    elif args.action == "status":
        out = get_full_status()
    elif args.action == "stop":
        out = stop_all()
    elif args.action == "rpc":
        try:
            raw = sys.stdin.read().strip()
            payload = json.loads(raw) if raw else {}
            out = dispatch_rpc(payload if isinstance(payload, dict) else {})
        except Exception as exc:
            out = {"ok": False, "error": str(exc)}
    else:
        out = {"error": "unknown action"}

    sys.stdout.write(json.dumps(out, ensure_ascii=False) + "\n")
    sys.stdout.flush()


if __name__ == "__main__":
    main()
