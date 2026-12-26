#!/usr/bin/env python3
"""
LiteDesk & Antigravity Cloud OTA + Remote Config Server (v3.0.0)
Runs directly on the Beijing VPS (port 8765) with zero frps/frpc/agy-bridge dependencies.
Provides 24/7:
  - Android APK OTA updates       (/api/app/latest, /api/app/download)
  - Windows LiteDesk PC OTA       (/api/litedesk-pc/latest, /api/litedesk-pc/download)
  - LiteDesk remote desktop sync  (/api/auth/verify, /api/remote-desktop/info)
  - Authenticated release publish (/api/admin/publish/android, /api/admin/publish/pc, /api/admin/remote-desktop)
"""
from __future__ import annotations

import base64
import hashlib
import json
import os
import re
import secrets
import subprocess
import time
import urllib.parse
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

SERVER_VERSION = "3.1.0"
BASE_DIR = Path(__file__).resolve().parent
DATA_DIR = BASE_DIR / "data"
ANDROID_DIR = DATA_DIR / "android"
LITEDESK_MOBILE_DIR = DATA_DIR / "litedesk-mobile"
PC_DIR = DATA_DIR / "pc"
CONFIG_PATH = BASE_DIR / "config.json"
REMOTE_DESKTOP_PATH = DATA_DIR / "remote-desktop.json"

MAX_UPLOAD_BYTES = 128 * 1024 * 1024  # 128 MB hard cap


def load_config() -> Dict[str, Any]:
    if not CONFIG_PATH.is_file():
        return {}
    try:
        raw = json.loads(CONFIG_PATH.read_text(encoding="utf-8-sig"))
        return raw if isinstance(raw, dict) else {}
    except Exception:
        return {}


def is_litedesk_server_active() -> bool:
    try:
        res = subprocess.run(
            ["systemctl", "is-active", "--quiet", "litedesk-server"],
            timeout=2,
        )
        return res.returncode == 0
    except Exception:
        return False


def is_litedesk_host_connected(port: int = 9443) -> bool:
    """Check if at least one established TCP connection is active on LiteDesk signaling port."""
    try:
        res = subprocess.run(
            ["ss", "-Htn", "state", "established", f"sport = :{port}"],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=2,
        )
        return bool((res.stdout or "").strip())
    except Exception:
        return False


def compute_sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest().upper()


def read_release_info(
    release_dir: Path,
    expected_ext: str,
    fallback_regex: str,
    download_path: str,
) -> Tuple[Dict[str, Any], Optional[Path]]:
    if not release_dir.is_dir():
        return ({"available": False}, None)

    manifest_path = release_dir / "latest.json"
    if manifest_path.is_file():
        try:
            raw = json.loads(manifest_path.read_text(encoding="utf-8-sig"))
            if isinstance(raw, dict):
                raw_name = str(raw.get("fileName") or "").strip()
                safe_name = Path(raw_name).name
                if (
                    safe_name
                    and safe_name == raw_name
                    and safe_name.lower().endswith(expected_ext)
                    and "/" not in raw_name
                    and "\\" not in raw_name
                ):
                    target = (release_dir / safe_name).resolve()
                    if target.parent == release_dir.resolve() and target.is_file():
                        stat = target.stat()
                        sha256 = str(raw.get("sha256") or "").strip().upper()
                        if len(sha256) != 64:
                            sha256 = compute_sha256(target)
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
                                "downloadPath": download_path,
                            },
                            target,
                        )
        except Exception:
            pass

    pat = re.compile(fallback_regex, re.IGNORECASE)
    candidates: List[Tuple[Tuple[int, int, int], Path, str]] = []
    for entry in release_dir.iterdir():
        if not entry.is_file():
            continue
        m = pat.match(entry.name)
        if m:
            ver_tuple = (int(m.group(1)), int(m.group(2)), int(m.group(3)))
            candidates.append((ver_tuple, entry, f"{ver_tuple[0]}.{ver_tuple[1]}.{ver_tuple[2]}"))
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
            "sha256": compute_sha256(best_path),
            "changelog": "",
            "publishedAt": int(stat.st_mtime * 1000),
            "downloadPath": download_path,
        },
        best_path,
    )


def prune_old_releases(release_dir: Path, ext: str, keep_file: str, keep_count: int = 2) -> None:
    files = [
        p
        for p in release_dir.iterdir()
        if p.is_file() and p.name.lower().endswith(ext) and p.name != keep_file
    ]
    files.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    for stale in files[max(0, keep_count - 1):]:
        try:
            stale.unlink()
        except OSError:
            pass


class CloudOtaHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt: str, *args: Any) -> None:
        ts = time.strftime("%Y-%m-%d %H:%M:%S")
        print(f"[{ts}] {self.client_address[0]} - {fmt % args}", flush=True)

    def _send_cors(self) -> None:
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.send_header("Access-Control-Allow-Headers", "Authorization, Content-Type, X-File-Name, X-Version-Name, X-Version-Code, X-File-SHA256, X-Changelog-B64")

    def _send_json(self, obj: Dict[str, Any], status: int = 200) -> None:
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self._send_cors()
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def _extract_token(self, query: Dict[str, List[str]]) -> str:
        auth = self.headers.get("Authorization", "")
        if auth.lower().startswith("bearer "):
            return auth[7:].strip()
        if "token" in query and query["token"]:
            return query["token"][0].strip()
        return ""

    def _check_admin_auth(self, query: Dict[str, List[str]]) -> bool:
        cfg = load_config()
        expected = str(cfg.get("adminToken") or "").strip()
        token = self._extract_token(query)
        return bool(expected) and secrets.compare_digest(token, expected)

    def _check_pc_ota_auth(self, query: Dict[str, List[str]]) -> bool:
        if self._check_admin_auth(query):
            return True
        cfg = load_config()
        litedesk_tok = str(cfg.get("litedeskServerToken") or "").strip()
        token = self._extract_token(query)
        return bool(litedesk_tok) and secrets.compare_digest(token, litedesk_tok)

    def _stream_file(self, file_path: Path, file_name: str, content_type: str, sha_header: str, sha256: str) -> None:
        stat = file_path.stat()
        self.send_response(HTTPStatus.OK)
        self._send_cors()
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(stat.st_size))
        self.send_header("Content-Disposition", f'attachment; filename="{file_name}"')
        self.send_header(sha_header, sha256)
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        try:
            with file_path.open("rb") as f:
                while True:
                    chunk = f.read(65536)
                    if not chunk:
                        break
                    self.wfile.write(chunk)
            self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_OPTIONS(self) -> None:
        self.send_response(HTTPStatus.NO_CONTENT)
        self._send_cors()
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path.rstrip("/") or "/"
        query = urllib.parse.parse_qs(parsed.query)

        if path == "/api/health":
            self._send_json(
                {
                    "ok": True,
                    "mode": "cloud-ota",
                    "version": SERVER_VERSION,
                    "litedeskServerRunning": is_litedesk_server_active(),
                    "litedeskHostOnline": is_litedesk_host_connected(9443),
                }
            )
            return

        # Windows LiteDesk PC OTA (scoped to litedeskServerToken or adminToken)
        if path == "/api/litedesk-pc/latest":
            if not self._check_pc_ota_auth(query):
                self._send_json({"error": "更新令牌无效或缺失"}, status=401)
                return
            meta, _ = read_release_info(
                PC_DIR, ".exe", r"^LiteDesk-v(\d+)\.(\d+)\.(\d+)-win-x64-setup\.exe$", "/api/litedesk-pc/download"
            )
            self._send_json(meta)
            return

        if path == "/api/litedesk-pc/download":
            if not self._check_pc_ota_auth(query):
                self._send_json({"error": "更新令牌无效或缺失"}, status=401)
                return
            meta, exe_path = read_release_info(
                PC_DIR, ".exe", r"^LiteDesk-v(\d+)\.(\d+)\.(\d+)-win-x64-setup\.exe$", "/api/litedesk-pc/download"
            )
            if not meta.get("available") or exe_path is None:
                self._send_json({"error": "云端尚未发布可用的 Windows 安装包"}, status=404)
                return
            self._stream_file(exe_path, meta["fileName"], "application/octet-stream", "X-File-SHA256", meta["sha256"])
            return

        # Standalone LiteDeskMobile Android OTA (scoped to litedeskServerToken or adminToken)
        if path == "/api/litedesk-mobile/latest":
            if not self._check_pc_ota_auth(query):
                self._send_json({"error": "更新令牌无效或缺失"}, status=401)
                return
            meta, _ = read_release_info(
                LITEDESK_MOBILE_DIR,
                ".apk",
                r"^LiteDeskMobile-v(\d+)\.(\d+)\.(\d+)-release\.apk$",
                "/api/litedesk-mobile/download",
            )
            self._send_json(meta)
            return

        if path == "/api/litedesk-mobile/download":
            if not self._check_pc_ota_auth(query):
                self._send_json({"error": "更新令牌无效或缺失"}, status=401)
                return
            meta, apk_path = read_release_info(
                LITEDESK_MOBILE_DIR,
                ".apk",
                r"^LiteDeskMobile-v(\d+)\.(\d+)\.(\d+)-release\.apk$",
                "/api/litedesk-mobile/download",
            )
            if not meta.get("available") or apk_path is None:
                self._send_json({"error": "云端尚未发布可用的 LiteDeskMobile APK 安装包"}, status=404)
                return
            self._stream_file(
                apk_path,
                meta["fileName"],
                "application/vnd.android.package-archive",
                "X-APK-SHA256",
                meta["sha256"],
            )
            return

        # All remaining endpoints require adminToken
        if not self._check_admin_auth(query):
            self._send_json({"error": "认证令牌无效或缺失"}, status=401)
            return

        if path == "/api/auth/verify":
            cfg = load_config()
            self._send_json(
                {
                    "ok": True,
                    "version": SERVER_VERSION,
                    "hostname": str(cfg.get("hostname") or "Cloud-VPS"),
                }
            )
            return

        if path == "/api/remote-desktop/info":
            raw: Dict[str, Any] = {}
            if REMOTE_DESKTOP_PATH.is_file():
                try:
                    loaded = json.loads(REMOTE_DESKTOP_PATH.read_text(encoding="utf-8-sig"))
                    if isinstance(loaded, dict):
                        raw = loaded
                except Exception:
                    raw = {}
            server_url = str(raw.get("serverUrl") or "").strip()
            public_server_url = str(raw.get("publicServerUrl") or server_url).strip()
            device_id = str(raw.get("deviceId") or "").strip()
            port = 9443
            try:
                u = urllib.parse.urlparse(public_server_url)
                if u.port:
                    port = u.port
            except Exception:
                pass
            self._send_json(
                {
                    "available": bool(device_id and public_server_url),
                    "serverUrl": server_url or public_server_url,
                    "publicServerUrl": public_server_url,
                    "deviceId": device_id,
                    "password": str(raw.get("password") or ""),
                    "serverToken": str(raw.get("serverToken") or ""),
                    "certFingerprint": str(raw.get("certFingerprint") or ""),
                    "insecureTls": bool(raw.get("insecureTls", False)),
                    "hostRunning": is_litedesk_host_connected(port),
                    "serverRunning": is_litedesk_server_active(),
                }
            )
            return

        if path == "/api/app/latest":
            meta, _ = read_release_info(
                ANDROID_DIR, ".apk", r"^Antigravity-v(\d+)\.(\d+)\.(\d+)-release\.apk$", "/api/app/download"
            )
            self._send_json(meta)
            return

        if path == "/api/app/download":
            meta, apk_path = read_release_info(
                ANDROID_DIR, ".apk", r"^Antigravity-v(\d+)\.(\d+)\.(\d+)-release\.apk$", "/api/app/download"
            )
            if not meta.get("available") or apk_path is None:
                self._send_json({"error": "云端尚未发布可用的 APK 安装包"}, status=404)
                return
            self._stream_file(
                apk_path,
                meta["fileName"],
                "application/vnd.android.package-archive",
                "X-APK-SHA256",
                meta["sha256"],
            )
            return

        self._send_json({"error": "Not Found"}, status=404)

    def do_POST(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path.rstrip("/") or "/"
        query = urllib.parse.parse_qs(parsed.query)

        if not self._check_admin_auth(query):
            self._send_json({"error": "认证令牌无效或缺失"}, status=401)
            return

        if path == "/api/admin/remote-desktop":
            length = int(self.headers.get("Content-Length") or "0")
            if length <= 0 or length > 256 * 1024:
                self._send_json({"error": "无效的请求体大小"}, status=400)
                return
            try:
                body = json.loads(self.rfile.read(length).decode("utf-8"))
                if not isinstance(body, dict):
                    raise ValueError("JSON body must be an object")
            except Exception as exc:
                self._send_json({"error": f"JSON 解析失败: {exc}"}, status=400)
                return

            DATA_DIR.mkdir(parents=True, exist_ok=True)
            REMOTE_DESKTOP_PATH.write_text(json.dumps(body, ensure_ascii=False, indent=2), encoding="utf-8")

            # Also keep litedeskServerToken synced in config.json if updated
            new_ld_tok = str(body.get("serverToken") or "").strip()
            new_host = str(body.get("hostname") or "").strip()
            if new_ld_tok or new_host:
                cfg = load_config()
                if new_ld_tok:
                    cfg["litedeskServerToken"] = new_ld_tok
                if new_host:
                    cfg["hostname"] = new_host
                CONFIG_PATH.write_text(json.dumps(cfg, ensure_ascii=False, indent=2), encoding="utf-8")

            self._send_json({"ok": True})
            return

        if path in ("/api/admin/publish/android", "/api/admin/publish/litedesk-mobile", "/api/admin/publish/pc"):
            if path.endswith("/litedesk-mobile"):
                release_dir, ext = LITEDESK_MOBILE_DIR, ".apk"
            elif path.endswith("/android"):
                release_dir, ext = ANDROID_DIR, ".apk"
            else:
                release_dir, ext = PC_DIR, ".exe"
            self._handle_publish_upload(release_dir, ext)
            return

        self._send_json({"error": "Not Found"}, status=404)

    def _handle_publish_upload(self, release_dir: Path, expected_ext: str) -> None:
        length = int(self.headers.get("Content-Length") or "0")
        if length <= 0 or length > MAX_UPLOAD_BYTES:
            self._send_json({"error": f"安装包大小非法（需在 1 ~ {MAX_UPLOAD_BYTES} 字节之间）"}, status=400)
            return

        raw_name = (self.headers.get("X-File-Name") or "").strip()
        safe_name = Path(raw_name).name
        if (
            not safe_name
            or safe_name != raw_name
            or "/" in raw_name
            or "\\" in raw_name
            or not safe_name.lower().endswith(expected_ext)
        ):
            self._send_json({"error": f"无效的文件名（必须以 {expected_ext} 结尾且不含路径）"}, status=400)
            return

        version_name = (self.headers.get("X-Version-Name") or "").strip()
        try:
            version_code = int((self.headers.get("X-Version-Code") or "0").strip() or "0")
        except ValueError:
            version_code = 0
        expected_sha = (self.headers.get("X-File-SHA256") or "").strip().upper()
        changelog_b64 = (self.headers.get("X-Changelog-B64") or "").strip()
        changelog = ""
        if changelog_b64:
            try:
                changelog = base64.b64decode(changelog_b64).decode("utf-8", errors="replace").strip()
            except Exception:
                changelog = ""

        release_dir.mkdir(parents=True, exist_ok=True)
        part_path = release_dir / f"{safe_name}.part"
        final_path = release_dir / safe_name

        hasher = hashlib.sha256()
        remaining = length
        try:
            with part_path.open("wb") as f:
                while remaining > 0:
                    chunk = self.rfile.read(min(65536, remaining))
                    if not chunk:
                        raise IOError("上传流提前中断")
                    f.write(chunk)
                    hasher.update(chunk)
                    remaining -= len(chunk)
            actual_sha = hasher.hexdigest().upper()
            if expected_sha and actual_sha != expected_sha:
                part_path.unlink(missing_ok=True)
                self._send_json(
                    {"error": f"SHA-256 校验失败（期望 {expected_sha[:12]}，实际 {actual_sha[:12]}）"},
                    status=400,
                )
                return

            part_path.replace(final_path)
            manifest = {
                "versionCode": version_code,
                "versionName": version_name,
                "fileName": safe_name,
                "sizeBytes": length,
                "sha256": actual_sha,
                "changelog": changelog,
                "publishedAt": int(time.time() * 1000),
            }
            (release_dir / "latest.json").write_text(
                json.dumps(manifest, ensure_ascii=False, indent=2),
                encoding="utf-8",
            )
            prune_old_releases(release_dir, expected_ext, safe_name, keep_count=2)
            self._send_json({"ok": True, "manifest": manifest})
        except Exception as exc:
            part_path.unlink(missing_ok=True)
            self._send_json({"error": f"保存安装包失败: {exc}"}, status=500)


def main() -> None:
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    ANDROID_DIR.mkdir(parents=True, exist_ok=True)
    LITEDESK_MOBILE_DIR.mkdir(parents=True, exist_ok=True)
    PC_DIR.mkdir(parents=True, exist_ok=True)
    port = int(os.environ.get("OTA_PORT") or "8765")
    srv = ThreadingHTTPServer(("0.0.0.0", port), CloudOtaHandler)
    print(f"[litedesk-ota] v{SERVER_VERSION} listening on 0.0.0.0:{port}", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        srv.server_close()


if __name__ == "__main__":
    main()
