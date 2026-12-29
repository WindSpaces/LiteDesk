import base64
import hashlib
import json
import os
import socket
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

import agy_bridge


class BridgeTests(unittest.TestCase):
    def setUp(self):
        self.tmpdir = tempfile.TemporaryDirectory()
        root = Path(self.tmpdir.name)
        self.brain = root / "brain"
        conv_dir = self.brain / "demo-conv-1234" / ".system_generated" / "logs"
        conv_dir.mkdir(parents=True, exist_ok=True)
        transcript = conv_dir / "transcript.jsonl"
        lines = [
            {
                "step_index": 0,
                "source": "USER_EXPLICIT",
                "type": "USER_INPUT",
                "created_at": "2026-12-15T06:10:00Z",
                "content": "<USER_REQUEST>\n帮我写一个原生 App\n</USER_REQUEST>\n<ADDITIONAL_METADATA>ignored</ADDITIONAL_METADATA>",
            },
            {
                "step_index": 1,
                "source": "MODEL",
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-15T06:10:02Z",
                "model": "gemini-4-neon-xhigh",
                "thinking": "Planning native architecture...",
                "input_tokens": 1000,
                "output_tokens": 200,
                "tool_calls": [{"name": "run_command", "arguments": {"CommandLine": "echo ok"}}],
            },
            {
                "step_index": 2,
                "source": "MODEL",
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-15T06:10:05Z",
                "model": "gemini-4-neon-xhigh",
                "content": "好的，已经为你构建完成原生 App！",
                "input_tokens": 500,
                "output_tokens": 100,
            },
        ]
        transcript.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines), encoding="utf-8")

        cfg = agy_bridge.BridgeConfig(
            {
                "host": "127.0.0.1",
                "port": 0,
                "token": "test-secret-token-123",
                "defaultWorkspace": str(root),
                "workspaceRoots": [str(root)],
                "brainDir": str(self.brain),
            }
        )
        self.litedesk_runtime = root / "litedesk-runtime.json"
        state = agy_bridge.BridgeState(
            cfg,
            sessions_path=root / "sessions.json",
            litedesk_runtime_path=self.litedesk_runtime,
        )
        self.server, self.state = agy_bridge.create_server(cfg, state)
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def tearDown(self):
        self.state.shutdown()
        self.server.shutdown()
        self.server.server_close()
        self.tmpdir.cleanup()

    def _req(self, path, method="GET", body=None, token="test-secret-token-123"):
        url = f"http://127.0.0.1:{self.port}{path}"
        headers = {}
        if token is not None:
            headers["Authorization"] = f"Bearer {token}"
        data = None
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, json.loads(resp.read().decode("utf-8"))

    def test_health_and_auth_guard(self):
        code, data = self._req("/api/health", token=None)
        self.assertEqual(code, 200)
        self.assertTrue(data["ok"])
        self.assertTrue(data["desktopBrainAvailable"])

        with self.assertRaises(urllib.error.HTTPError) as ctx:
            self._req("/api/sessions", token="wrong-token")
        self.assertEqual(ctx.exception.code, 401)

    def test_desktop_transcript_sync_and_session_crud(self):
        code, data = self._req("/api/sessions")
        self.assertEqual(code, 200)
        desktop = [s for s in data["sessions"] if s["source"] == "desktop"]
        self.assertEqual(len(desktop), 1)
        self.assertEqual(desktop[0]["title"], "帮我写一个原生 App")

        code, detail = self._req("/api/sessions/desktop:demo-conv-1234")
        self.assertEqual(code, 200)
        msgs = detail["session"]["messages"]
        self.assertEqual(len(msgs), 2)
        self.assertEqual(msgs[0]["content"], "帮我写一个原生 App")
        self.assertIn("Planning native architecture", msgs[1]["thinking"])
        self.assertIn("构建完成原生 App", msgs[1]["content"])
        self.assertEqual(msgs[1]["toolCalls"][0]["name"], "run_command")

        # Create, update, delete native bridge session
        code, created = self._req("/api/sessions", method="POST", body={"title": "移动端测试", "model": "flash"})
        self.assertEqual(code, 201)
        sid = created["session"]["id"]

        code, updated = self._req(f"/api/sessions/{sid}", method="PATCH", body={"title": "已重命名", "mode": "plan"})
        self.assertEqual(code, 200)
        self.assertEqual(updated["session"]["title"], "已重命名")
        self.assertEqual(updated["session"]["mode"], "plan")

        code, deleted = self._req(f"/api/sessions/{sid}", method="DELETE")
        self.assertEqual(code, 200)
        self.assertTrue(deleted["ok"])

    def test_pair_qr_svg_generation(self):
        url = f"http://127.0.0.1:{self.port}/api/pair-qr.svg?url=http://192.168.1.2:8765&name=PC"
        with urllib.request.urlopen(url, timeout=5) as resp:
            self.assertEqual(resp.status, 200)
            svg = resp.read().decode("utf-8")
            self.assertIn("<svg", svg)

    def test_proxy_headers_block_loopback_pair_endpoints(self):
        # Simulate external user arriving through local cloudflared tunnel (socket is 127.0.0.1,
        # but Cloudflare adds CF-Connecting-IP / X-Forwarded-For and public Host header)
        for path in ("/pair", "/api/pair-info", "/api/pair-qr.svg"):
            req = urllib.request.Request(
                f"http://127.0.0.1:{self.port}{path}",
                headers={"CF-Connecting-IP": "1.2.3.4", "Host": "demo.trycloudflare.com"},
            )
            with self.assertRaises(urllib.error.HTTPError) as ctx:
                urllib.request.urlopen(req, timeout=5)
            self.assertEqual(ctx.exception.code, 403)

        # Also reject X-Forwarded-For alone even if Host were localhost
        req2 = urllib.request.Request(
            f"http://127.0.0.1:{self.port}/api/pair-info",
            headers={"X-Forwarded-For": "8.8.8.8"},
        )
        with self.assertRaises(urllib.error.HTTPError) as ctx2:
            urllib.request.urlopen(req2, timeout=5)
        self.assertEqual(ctx2.exception.code, 403)

    def test_frpc_127_0_0_2_cannot_forge_loopback_pair_endpoints(self):
        # Start a server bound to 0.0.0.0 (just like production) and connect via 127.0.0.2 (frpc path)
        cfg = agy_bridge.BridgeConfig({"host": "0.0.0.0", "port": 0, "token": "tok-frpc-test"})
        srv, st = agy_bridge.create_server(cfg, agy_bridge.BridgeState(cfg, sessions_path=Path(self.tmpdir.name) / "s2.json"))
        p = srv.server_address[1]
        th = threading.Thread(target=srv.serve_forever, daemon=True)
        th.start()
        try:
            for path in ("/pair", "/api/pair-info"):
                req = urllib.request.Request(
                    f"http://127.0.0.2:{p}{path}",
                    headers={"Host": f"127.0.0.1:{p}"},
                )
                with self.assertRaises(urllib.error.HTTPError) as ctx:
                    urllib.request.urlopen(req, timeout=5)
                self.assertEqual(ctx.exception.code, 403)
        finally:
            st.shutdown()
            srv.shutdown()
            srv.server_close()

    def test_remote_desktop_info_endpoint(self):
        # Must reject unauthenticated callers
        with self.assertRaises(urllib.error.HTTPError) as ctx:
            self._req("/api/remote-desktop/info", token=None)
        self.assertEqual(ctx.exception.code, 401)

        # Missing runtime file -> available=False
        code, empty_info = self._req("/api/remote-desktop/info")
        self.assertEqual(code, 200)
        self.assertFalse(empty_info["available"])

        # Populated runtime file (including UTF-8 BOM from PowerShell) -> available=True
        sample = {
            "serverUrl": "wss://192.168.18.141:9443",
            "publicServerUrl": "wss://demo-signal.trycloudflare.com",
            "deviceId": "pc-main",
            "password": "test-pass-99",
            "serverToken": "tok-abc-123",
            "certFingerprint": "AA:BB:CC:DD",
            "insecureTls": False,
        }
        self.litedesk_runtime.write_text(json.dumps(sample), encoding="utf-8-sig")
        code, info = self._req("/api/remote-desktop/info")
        self.assertEqual(code, 200)
        self.assertTrue(info["available"])
        self.assertEqual(info["serverUrl"], "wss://192.168.18.141:9443")
        self.assertEqual(info["publicServerUrl"], "wss://demo-signal.trycloudflare.com")
        self.assertEqual(info["deviceId"], "pc-main")
        # BRIDGE-05: Long-lived host password & global serverToken must NEVER be returned to mobile devices
        self.assertEqual(info["password"], "")
        self.assertEqual(info["serverToken"], "")
        self.assertTrue(info["credentialsRedacted"])
        self.assertEqual(info["certFingerprint"], "AA:BB:CC:DD")
        self.assertIsInstance(info["hostRunning"], bool)
        self.assertIsInstance(info["serverRunning"], bool)

        # When litedesk-runtime.json omits publicServerUrl, auto-derive single-tunnel /ws/litedesk URL
        sample_single = dict(sample)
        sample_single["publicServerUrl"] = ""
        self.litedesk_runtime.write_text(json.dumps(sample_single), encoding="utf-8")
        self.state.config.custom_public_url = "https://shared-one.trycloudflare.com"
        code, derived = self._req("/api/remote-desktop/info")
        self.assertEqual(code, 200)
        self.assertEqual(derived["publicServerUrl"], "wss://shared-one.trycloudflare.com/ws/litedesk")

    def test_litedesk_ws_single_tunnel_proxy(self):
        # Spin up a tiny loopback WebSocket echo server pretending to be litedesk-server
        ws_sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        ws_sock.bind(("127.0.0.1", 0))
        ws_sock.listen(1)
        ws_port = ws_sock.getsockname()[1]

        def _mock_ws_server():
            conn, _ = ws_sock.accept()
            try:
                req = b""
                while b"\r\n\r\n" not in req:
                    chunk = conn.recv(4096)
                    if not chunk:
                        return
                    req += chunk
                m_key = None
                for line in req.decode("utf-8", errors="replace").split("\r\n"):
                    if line.lower().startswith("sec-websocket-key:"):
                        m_key = line.split(":", 1)[1].strip()
                accept = base64.b64encode(
                    hashlib.sha1((m_key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("utf-8")).digest()
                ).decode("ascii")
                resp = (
                    "HTTP/1.1 101 Switching Protocols\r\n"
                    "Upgrade: websocket\r\n"
                    "Connection: Upgrade\r\n"
                    f"Sec-WebSocket-Accept: {accept}\r\n\r\n"
                ).encode("utf-8")
                conn.sendall(resp)
                payload = conn.recv(1024)
                conn.sendall(b"ECHO:" + payload)
            finally:
                conn.close()
                ws_sock.close()

        t = threading.Thread(target=_mock_ws_server, daemon=True)
        t.start()

        self.state.litedesk_port = ws_port
        self.state.litedesk_tls = False

        cli = socket.create_connection(("127.0.0.1", self.port), timeout=5)
        try:
            key = base64.b64encode(b"0123456789abcdef").decode("ascii")
            upgrade_req = (
                "GET /ws/litedesk HTTP/1.1\r\n"
                f"Host: 127.0.0.1:{self.port}\r\n"
                "Upgrade: websocket\r\n"
                "Connection: Upgrade\r\n"
                f"Sec-WebSocket-Key: {key}\r\n"
                "Sec-WebSocket-Version: 13\r\n\r\n"
            ).encode("utf-8")
            cli.sendall(upgrade_req)
            resp = b""
            while b"\r\n\r\n" not in resp:
                resp += cli.recv(4096)
            self.assertIn(b"101 Switching Protocols", resp)
            cli.sendall(b"PING_LITEDESK")
            echoed = cli.recv(1024)
            self.assertEqual(echoed, b"ECHO:PING_LITEDESK")
        finally:
            cli.close()
            t.join(timeout=3)

    def test_cloudflare_429_exponential_backoff_persistence(self):
        state_file = Path(self.tmpdir.name) / "tunnel-state.json"
        tm = agy_bridge.CloudflareTunnelManager(port=8765, state_path=state_file)
        d1 = tm.record_rate_limit("quick tunnel provisioning failed with status 429")
        self.assertGreaterEqual(d1, 30.0)
        self.assertEqual(tm.consecutive_429, 1)
        self.assertGreater(tm.retry_in_seconds(), 0)

        d2 = tm.record_rate_limit("quick tunnel provisioning failed with status 429")
        self.assertGreaterEqual(d2, 60.0)
        self.assertEqual(tm.consecutive_429, 2)

        # Persisted cooldown survives new manager instance (prevents rapid restart 429 spam)
        tm2 = agy_bridge.CloudflareTunnelManager(port=8765, state_path=state_file)
        self.assertEqual(tm2.consecutive_429, 2)
        self.assertGreater(tm2.retry_in_seconds(), 0)

        # Regex must NEVER match Cloudflare's API endpoint https://api.trycloudflare.com
        self.assertIsNone(agy_bridge.TRYCLOUDFLARE_RE.search("ERR failed to request quick Tunnel from https://api.trycloudflare.com/tunnel: 429"))
        m = agy_bridge.TRYCLOUDFLARE_RE.search("|  https://sunny-lake-cloud-nine.trycloudflare.com  |")
        self.assertIsNotNone(m)
        self.assertEqual(m.group(0), "https://sunny-lake-cloud-nine.trycloudflare.com")

    def test_sse_streaming_with_mock_agy(self):
        root = Path(self.tmpdir.name)
        mock_py = root / "mock_agy.py"
        mock_py.write_text(
            "import json, sys\n"
            "for line in sys.stdin:\n"
            "    msg = json.loads(line)\n"
            "    prompt = msg['message']['content']\n"
            "    print(json.dumps({'event':'init','conversation_id':'conv-mock-1','init':{'cwd':'.','model':'flash','permission_mode':'auto'}}), flush=True)\n"
            "    print(json.dumps({'event':'step_update','step_update':{'conversation_id':'conv-mock-1','step_index':1,'state':'ACTIVE','step_type':'tool','tool_name':'run_command','tool_info':{'name':'run_command','parameters':{'CommandLine':'dir'}}}}), flush=True)\n"
            "    print(json.dumps({'event':'step_update','step_update':{'conversation_id':'conv-mock-1','step_index':1,'state':'DONE','step_type':'tool','tool_name':'run_command','duration_seconds':0.12,'tool_info':{'name':'run_command','parameters':{'CommandLine':'dir'},'output':'ok'}}}), flush=True)\n"
            "    print(json.dumps({'event':'step_update','step_update':{'conversation_id':'conv-mock-1','step_index':2,'state':'ACTIVE','step_type':'agent_response','text_delta':'你好，'}}), flush=True)\n"
            "    print(json.dumps({'event':'step_update','step_update':{'conversation_id':'conv-mock-1','step_index':2,'state':'DONE','step_type':'agent_response','text_delta':'已收到：'+prompt}}), flush=True)\n"
            "    print(json.dumps({'event':'result','result':{'conversation_id':'conv-mock-1','status':'SUCCESS','response':'你好，已收到：'+prompt,'duration_seconds':0.42,'num_turns':1,'usage':{'total_tokens':321}}}), flush=True)\n",
            encoding="utf-8",
        )
        if os.name == "nt":
            mock_bin = root / "mock_agy.bat"
            mock_bin.write_text(f'@echo off\n"{sys.executable}" "{mock_py}" %*\n', encoding="utf-8")
        else:
            mock_bin = root / "mock_agy.sh"
            mock_bin.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{mock_py}" "$@"\n', encoding="utf-8")
            mock_bin.chmod(0o755)
        self.state.config.agy_path = str(mock_bin)

        _, created = self._req("/api/sessions", method="POST", body={"title": "流式测试", "model": "flash"})
        sid = created["session"]["id"]

        url = f"http://127.0.0.1:{self.port}/api/sessions/{sid}/messages"
        req = urllib.request.Request(
            url,
            data=json.dumps({"prompt": "测试原生流式"}).encode("utf-8"),
            headers={"Authorization": "Bearer test-secret-token-123", "Content-Type": "application/json"},
            method="POST",
        )
        events = []
        with urllib.request.urlopen(req, timeout=10) as resp:
            self.assertEqual(resp.status, 200)
            self.assertIn("text/event-stream", resp.headers.get("Content-Type", ""))
            event_name = None
            for raw in resp:
                line = raw.decode("utf-8").strip()
                if line.startswith("event:"):
                    event_name = line[6:].strip()
                elif line.startswith("data:") and event_name:
                    events.append((event_name, json.loads(line[5:].strip())))
                    event_name = None

        event_types = [e[0] for e in events]
        self.assertIn("init", event_types)
        self.assertIn("tool_update", event_types)
        self.assertIn("text_delta", event_types)
        self.assertIn("done", event_types)

        # Verify persistence into sessions.json
        _, detail = self._req(f"/api/sessions/{sid}")
        sess = detail["session"]
        self.assertEqual(sess["agyConversationId"], "conv-mock-1")
        self.assertEqual(len(sess["messages"]), 2)
        self.assertEqual(sess["messages"][1]["content"], "你好，已收到：测试原生流式")
        self.assertEqual(sess["messages"][1]["toolCalls"][0]["output"], "ok")
        self.assertEqual(sess["messages"][1]["totalTokens"], 321)

    def test_ota_app_update_latest_and_download(self):
        dist = Path(self.tmpdir.name) / "dist"
        dist.mkdir(parents=True, exist_ok=True)
        self.state.dist_dir = dist

        # Unauthenticated calls must be rejected with 401
        with self.assertRaises(urllib.error.HTTPError) as ctx1:
            self._req("/api/app/latest", token=None)
        self.assertEqual(ctx1.exception.code, 401)
        with self.assertRaises(urllib.error.HTTPError) as ctx2:
            self._req("/api/app/download", token=None)
        self.assertEqual(ctx2.exception.code, 401)

        # Empty dist returns available=False
        code, empty_meta = self._req("/api/app/latest")
        self.assertEqual(code, 200)
        self.assertFalse(empty_meta["available"])

        # Publish fake release APK + latest.json
        apk_bytes = b"PK\x03\x04fake-antigravity-apk-payload-2.6.0" * 512
        apk_file = dist / "Antigravity-v2.6.0-release.apk"
        apk_file.write_bytes(apk_bytes)
        import hashlib
        expected_sha = hashlib.sha256(apk_bytes).hexdigest().upper()
        (dist / "latest.json").write_text(
            json.dumps(
                {
                    "versionCode": 9,
                    "versionName": "2.6.0",
                    "fileName": apk_file.name,
                    "sizeBytes": len(apk_bytes),
                    "sha256": expected_sha,
                    "changelog": "新增云端检查更新",
                    "publishedAt": 1765865000000,
                }
            ),
            encoding="utf-8",
        )

        code, meta = self._req("/api/app/latest")
        self.assertEqual(code, 200)
        self.assertTrue(meta["available"])
        self.assertEqual(meta["versionCode"], 9)
        self.assertEqual(meta["versionName"], "2.6.0")
        self.assertEqual(meta["sha256"], expected_sha)
        self.assertEqual(meta["sizeBytes"], len(apk_bytes))

        # Stream download and verify binary + headers
        dl_req = urllib.request.Request(
            f"http://127.0.0.1:{self.port}/api/app/download",
            headers={"Authorization": "Bearer test-secret-token-123"},
        )
        with urllib.request.urlopen(dl_req, timeout=5) as resp:
            self.assertEqual(resp.status, 200)
            self.assertEqual(resp.headers.get("Content-Type"), "application/vnd.android.package-archive")
            self.assertEqual(resp.headers.get("X-APK-SHA256"), expected_sha)
            downloaded = resp.read()
        self.assertEqual(downloaded, apk_bytes)

        # Path traversal inside latest.json must NOT leak files outside dist/
        secret_file = Path(self.tmpdir.name) / "secret.apk"
        secret_file.write_bytes(b"SECRET")
        (dist / "latest.json").write_text(
            json.dumps({"versionCode": 99, "versionName": "9.9.9", "fileName": "../secret.apk"}),
            encoding="utf-8",
        )
        code, safe_meta = self._req("/api/app/latest")
        self.assertEqual(code, 200)
        self.assertEqual(safe_meta["fileName"], "Antigravity-v2.6.0-release.apk")

    def test_ota_litedesk_pc_update_latest_and_download(self):
        pc_dist = Path(self.tmpdir.name) / "pc_dist"
        pc_dist.mkdir(parents=True, exist_ok=True)
        self.state.pc_dist_dir = pc_dist

        litedesk_token = "litedesk-pc-server-token-abc"
        self.litedesk_runtime.write_text(
            json.dumps({"serverToken": litedesk_token, "deviceId": "pc-main"}),
            encoding="utf-8",
        )

        # Unauthenticated calls must be rejected with 401
        with self.assertRaises(urllib.error.HTTPError) as ctx1:
            self._req("/api/litedesk-pc/latest", token=None)
        self.assertEqual(ctx1.exception.code, 401)
        with self.assertRaises(urllib.error.HTTPError) as ctx2:
            self._req("/api/litedesk-pc/download", token=None)
        self.assertEqual(ctx2.exception.code, 401)

        # Privilege isolation: LiteDesk serverToken must NOT unlock Antigravity /api/sessions
        with self.assertRaises(urllib.error.HTTPError) as ctx3:
            self._req("/api/sessions", token=litedesk_token)
        self.assertEqual(ctx3.exception.code, 401)

        # Empty dist returns available=False
        code, empty_meta = self._req("/api/litedesk-pc/latest", token=litedesk_token)
        self.assertEqual(code, 200)
        self.assertFalse(empty_meta["available"])

        # Publish fake LiteDesk Windows installer + latest.json
        exe_bytes = b"MZfake-litedesk-win-x64-setup-payload-2.7.0" * 512
        exe_file = pc_dist / "LiteDesk-v2.7.0-win-x64-setup.exe"
        exe_file.write_bytes(exe_bytes)
        expected_sha = hashlib.sha256(exe_bytes).hexdigest().upper()
        (pc_dist / "latest.json").write_text(
            json.dumps(
                {
                    "versionCode": 20700,
                    "versionName": "2.7.0",
                    "fileName": exe_file.name,
                    "sizeBytes": len(exe_bytes),
                    "sha256": expected_sha,
                    "changelog": "新增 Windows 客户端云端检查更新",
                    "publishedAt": 1765868000000,
                }
            ),
            encoding="utf-8",
        )

        code, meta = self._req("/api/litedesk-pc/latest", token=litedesk_token)
        self.assertEqual(code, 200)
        self.assertTrue(meta["available"])
        self.assertEqual(meta["versionCode"], 20700)
        self.assertEqual(meta["versionName"], "2.7.0")
        self.assertEqual(meta["sha256"], expected_sha)
        self.assertEqual(meta["sizeBytes"], len(exe_bytes))

        # Stream download with LiteDesk serverToken and verify SHA-256 header + payload
        dl_req = urllib.request.Request(
            f"http://127.0.0.1:{self.port}/api/litedesk-pc/download",
            headers={"Authorization": f"Bearer {litedesk_token}"},
        )
        with urllib.request.urlopen(dl_req, timeout=5) as resp:
            self.assertEqual(resp.status, 200)
            self.assertEqual(resp.headers.get("X-File-SHA256"), expected_sha)
            downloaded = resp.read()
        self.assertEqual(downloaded, exe_bytes)

        # Path traversal inside latest.json must NOT leak files outside pc_dist/
        secret_exe = Path(self.tmpdir.name) / "secret.exe"
        secret_exe.write_bytes(b"SECRET")
        (pc_dist / "latest.json").write_text(
            json.dumps({"versionCode": 99999, "versionName": "9.9.9", "fileName": "../secret.exe"}),
            encoding="utf-8",
        )
        code, safe_meta = self._req("/api/litedesk-pc/latest", token=litedesk_token)
        self.assertEqual(code, 200)
        self.assertEqual(safe_meta["fileName"], "LiteDesk-v2.7.0-win-x64-setup.exe")

    def test_default_pc_dist_dir_resolves_repo_root_dist_and_env_override(self):
        import os

        expected_repo_dist = (Path(agy_bridge.__file__).resolve().parents[2] / "dist").resolve()
        prev = os.environ.pop("LITEDESK_PC_DIST_DIR", None)
        try:
            default_state = agy_bridge.BridgeState(
                self.state.config,
                sessions_path=Path(self.tmpdir.name) / "sessions-default.json",
                litedesk_runtime_path=self.litedesk_runtime,
            )
            self.assertEqual(default_state.pc_dist_dir.resolve(), expected_repo_dist)
            self.assertNotIn("RemoteControl", str(default_state.pc_dist_dir))

            override_dir = Path(self.tmpdir.name) / "override_pc_dist"
            override_dir.mkdir(parents=True, exist_ok=True)
            exe_bytes = b"MZdefault-path-installer-v3.5.4" * 64
            exe_file = override_dir / "LiteDesk-v3.5.4-win-x64-setup.exe"
            exe_file.write_bytes(exe_bytes)
            expected_sha = hashlib.sha256(exe_bytes).hexdigest().upper()
            (override_dir / "latest.json").write_text(
                json.dumps(
                    {
                        "versionCode": 30504,
                        "versionName": "3.5.4",
                        "fileName": exe_file.name,
                        "sizeBytes": len(exe_bytes),
                        "sha256": expected_sha,
                    }
                ),
                encoding="utf-8",
            )
            os.environ["LITEDESK_PC_DIST_DIR"] = str(override_dir)
            env_state = agy_bridge.BridgeState(
                self.state.config,
                sessions_path=Path(self.tmpdir.name) / "sessions-env.json",
                litedesk_runtime_path=self.litedesk_runtime,
            )
            self.assertEqual(env_state.pc_dist_dir.resolve(), override_dir.resolve())
            meta, resolved_path = env_state.get_latest_pc_client_info()
            self.assertTrue(meta["available"])
            self.assertEqual(meta["fileName"], exe_file.name)
            self.assertEqual(meta["sha256"], expected_sha)
            self.assertEqual(resolved_path.resolve(), exe_file.resolve())
        finally:
            if prev is None:
                os.environ.pop("LITEDESK_PC_DIST_DIR", None)
            else:
                os.environ["LITEDESK_PC_DIST_DIR"] = prev

    def test_device_level_pairing_scopes_last_used_and_revocation(self):
        # 1. Proxy-forwarded calls cannot manage local devices
        proxy_req = urllib.request.Request(
            f"http://127.0.0.1:{self.port}/api/local/devices",
            headers={"X-Forwarded-For": "203.0.113.10"},
        )
        with self.assertRaises(urllib.error.HTTPError) as ctx_proxy:
            urllib.request.urlopen(proxy_req, timeout=5)
        self.assertEqual(ctx_proxy.exception.code, 403)

        # 2. Mint Device A (minimal scopes: chat + updates only) and Device B (full scopes)
        code_a, issued_a = self._req(
            "/api/local/devices",
            method="POST",
            body={"name": "Pixel 9", "scopes": ["chat", "updates"]},
            token=None,
        )
        self.assertEqual(code_a, 201)
        dev_a_id = issued_a["device"]["deviceId"]
        tok_a = issued_a["token"]
        self.assertIn("deviceId=" + dev_a_id, issued_a["pairUri"])

        code_b, issued_b = self._req(
            "/api/local/devices",
            method="POST",
            body={"name": "iPad Pro", "scopes": ["chat", "tools", "workspace", "remote", "updates"]},
            token=None,
        )
        self.assertEqual(code_b, 201)
        dev_b_id = issued_b["device"]["deviceId"]
        tok_b = issued_b["token"]
        self.assertNotEqual(tok_a, tok_b)
        self.assertNotEqual(dev_a_id, dev_b_id)

        # 3. Scope isolation for Device A (allowed: chat/plan + updates; denied 403: tools/workspace/remote)
        code, sessions_a = self._req("/api/sessions", token=tok_a)
        self.assertEqual(code, 200)
        self.assertIn("sessions", sessions_a)

        code, upd_a = self._req("/api/app/latest", token=tok_a)
        self.assertEqual(code, 200)

        code, plan_sess = self._req(
            "/api/sessions",
            method="POST",
            body={"title": "只读规划", "mode": "plan"},
            token=tok_a,
        )
        self.assertEqual(code, 201)
        self.assertEqual(plan_sess["session"]["mode"], "plan")

        for denied_path, method, payload in [
            ("/api/workspaces", "GET", None),
            ("/api/remote-desktop/info", "GET", None),
            ("/api/sessions", "POST", {"title": "越权工具", "mode": "auto"}),
            ("/api/sessions", "POST", {"title": "越权工作区", "mode": "plan", "workspace": self.tmpdir.name}),
        ]:
            with self.assertRaises(urllib.error.HTTPError) as ctx:
                self._req(denied_path, method=method, body=payload, token=tok_a)
            self.assertEqual(ctx.exception.code, 403, f"Expected 403 for {method} {denied_path}")

        # WebSocket /ws/litedesk must reject Device A (missing 'remote' scope -> 403)
        with self.assertRaises(urllib.error.HTTPError) as ctx_ws_a:
            self._req("/ws/litedesk", token=tok_a)
        self.assertEqual(ctx_ws_a.exception.code, 403)

        # 4. Device B has full scopes and still NEVER receives raw LiteDesk host password or global serverToken
        self.litedesk_runtime.write_text(
            json.dumps(
                {
                    "serverUrl": "wss://192.168.1.9:9443",
                    "deviceId": "pc-work",
                    "password": "super-secret-host-password",
                    "serverToken": "global-secret-server-token",
                    "certFingerprint": "11:22:33",
                }
            ),
            encoding="utf-8",
        )
        code, ws_b = self._req("/api/workspaces", token=tok_b)
        self.assertEqual(code, 200)
        code, rd_b = self._req("/api/remote-desktop/info", token=tok_b)
        self.assertEqual(code, 200)
        self.assertTrue(rd_b["available"])
        self.assertEqual(rd_b["password"], "")
        self.assertEqual(rd_b["serverToken"], "")
        self.assertTrue(rd_b["credentialsRedacted"])

        # 5. Local device listing tracks lastUsedAt and never exposes tokenHash/token
        code, listed = self._req("/api/local/devices", token=None)
        self.assertEqual(code, 200)
        by_id = {d["deviceId"]: d for d in listed["devices"]}
        self.assertGreater(by_id[dev_a_id]["lastUsedAt"], 0)
        self.assertGreater(by_id[dev_b_id]["lastUsedAt"], 0)
        self.assertNotIn("tokenHash", by_id[dev_a_id])
        self.assertNotIn("token", by_id[dev_a_id])

        # 6. Revoking Device A blocks Device A everywhere immediately while Device B stays 100% operational
        code, rev = self._req(f"/api/local/devices/{dev_a_id}", method="DELETE", token=None)
        self.assertEqual(code, 200)
        self.assertTrue(rev["device"]["revoked"])

        for revoked_path in ["/api/sessions", "/api/app/latest", "/api/app/download", "/api/remote-desktop/info", "/ws/litedesk"]:
            with self.assertRaises(urllib.error.HTTPError) as ctx_rev:
                self._req(revoked_path, token=tok_a)
            self.assertEqual(ctx_rev.exception.code, 401, f"Expected 401 after revocation on {revoked_path}")

        # Device B is completely unaffected by Device A revocation
        code, ok_b = self._req("/api/sessions", token=tok_b)
        self.assertEqual(code, 200)
        code, rd_b2 = self._req("/api/remote-desktop/info", token=tok_b)
        self.assertEqual(code, 200)


if __name__ == "__main__":
    unittest.main(verbosity=2)
