#!/usr/bin/env python3
"""
Unit tests for LiteDesk unified multi-product Cloud OTA server (`services/ota-server/ota_server.py`).
Verifies authentication, release publishing, filename sanitization, SHA-256 integrity, and path traversal protection.
"""
from __future__ import annotations

import base64
import hashlib
import http.client
import json
import tempfile
import threading
import unittest
from pathlib import Path

import ota_server


class OtaServerSecurityAndPublishTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.orig_base = ota_server.BASE_DIR
        self.orig_data = ota_server.DATA_DIR
        self.orig_android = ota_server.ANDROID_DIR
        self.orig_mobile = ota_server.LITEDESK_MOBILE_DIR
        self.orig_pc = ota_server.PC_DIR
        self.orig_cfg = ota_server.CONFIG_PATH
        self.orig_rd = ota_server.REMOTE_DESKTOP_PATH

        ota_server.BASE_DIR = self.root
        ota_server.DATA_DIR = self.root / "data"
        ota_server.ANDROID_DIR = ota_server.DATA_DIR / "android"
        ota_server.LITEDESK_MOBILE_DIR = ota_server.DATA_DIR / "litedesk-mobile"
        ota_server.PC_DIR = ota_server.DATA_DIR / "pc"
        ota_server.CONFIG_PATH = self.root / "config.json"
        ota_server.REMOTE_DESKTOP_PATH = ota_server.DATA_DIR / "remote-desktop.json"

        self.admin_token = "test-admin-token-0123456789abcdef"
        self.litedesk_token = "test-server-token-abcdef0123456789"
        ota_server.CONFIG_PATH.write_text(
            json.dumps(
                {
                    "adminToken": self.admin_token,
                    "litedeskServerToken": self.litedesk_token,
                }
            ),
            encoding="utf-8",
        )

        self.httpd = ota_server.ThreadingHTTPServer(("127.0.0.1", 0), ota_server.CloudOtaHandler)
        self.port = self.httpd.server_address[1]
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    def tearDown(self) -> None:
        self.httpd.shutdown()
        self.httpd.server_close()
        ota_server.BASE_DIR = self.orig_base
        ota_server.DATA_DIR = self.orig_data
        ota_server.ANDROID_DIR = self.orig_android
        ota_server.LITEDESK_MOBILE_DIR = self.orig_mobile
        ota_server.PC_DIR = self.orig_pc
        ota_server.CONFIG_PATH = self.orig_cfg
        ota_server.REMOTE_DESKTOP_PATH = self.orig_rd
        self._tmp.cleanup()

    def _req(self, method: str, path: str, body: bytes | None = None, headers: dict | None = None):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            conn.request(method, path, body=body, headers=headers or {})
            resp = conn.getresponse()
            data = resp.read()
            return resp.status, data, dict(resp.getheaders())
        finally:
            conn.close()

    def test_health_endpoint_is_public(self) -> None:
        status, data, _ = self._req("GET", "/api/health")
        self.assertEqual(status, 200)
        parsed = json.loads(data.decode("utf-8"))
        self.assertTrue(parsed["ok"])
        self.assertEqual(parsed["mode"], "cloud-ota")

    def test_publish_requires_admin_auth(self) -> None:
        payload = b"PK\x03\x04fake-apk"
        sha = hashlib.sha256(payload).hexdigest().upper()
        headers = {
            "X-File-Name": "LiteDeskMobile-v1.0.0-release.apk",
            "X-Version-Name": "1.0.0",
            "X-Version-Code": "1",
            "X-File-SHA256": sha,
        }
        status, _, _ = self._req("POST", "/api/admin/publish/litedesk-mobile", payload, headers)
        self.assertEqual(status, 401)

        headers["Authorization"] = f"Bearer {self.litedesk_token}"
        status, _, _ = self._req("POST", "/api/admin/publish/litedesk-mobile", payload, headers)
        self.assertEqual(status, 401)

    def test_publish_rejects_path_traversal_and_bad_ext_and_bad_sha256(self) -> None:
        payload = b"PK\x03\x04fake-apk"
        sha = hashlib.sha256(payload).hexdigest().upper()

        # Path traversal attempt in filename (basename sanitized or rejected if wrong ext)
        bad_ext_headers = {
            "Authorization": f"Bearer {self.admin_token}",
            "X-File-Name": "../../etc/passwd",
            "X-Version-Name": "1.0.0",
            "X-Version-Code": "1",
            "X-File-SHA256": sha,
        }
        status, _, _ = self._req("POST", "/api/admin/publish/litedesk-mobile", payload, bad_ext_headers)
        self.assertEqual(status, 400)

        # Mismatched SHA-256 rejected
        bad_sha_headers = {
            "Authorization": f"Bearer {self.admin_token}",
            "X-File-Name": "LiteDeskMobile-v1.0.0-release.apk",
            "X-Version-Name": "1.0.0",
            "X-Version-Code": "1",
            "X-File-SHA256": "0" * 64,
        }
        status, _, _ = self._req("POST", "/api/admin/publish/litedesk-mobile", payload, bad_sha_headers)
        self.assertEqual(status, 400)

    def test_multi_product_publish_and_channel_isolation(self) -> None:
        mob_apk = b"PK\x03\x04controller-apk-payload"
        mob_sha = hashlib.sha256(mob_apk).hexdigest().upper()
        pc_exe = b"MZ\x90\x00desktop-installer-payload"
        pc_sha = hashlib.sha256(pc_exe).hexdigest().upper()

        # Publish android-controller (com.litedesk.mobile)
        status, data, _ = self._req(
            "POST",
            "/api/admin/publish/litedesk-mobile",
            mob_apk,
            {
                "Authorization": f"Bearer {self.admin_token}",
                "X-File-Name": "LiteDeskMobile-v1.2.0-release.apk",
                "X-Version-Name": "1.2.0",
                "X-Version-Code": "6",
                "X-File-SHA256": mob_sha,
                "X-Changelog-B64": base64.b64encode("controller release".encode("utf-8")).decode("ascii"),
            },
        )
        self.assertEqual(status, 200)
        self.assertTrue(json.loads(data)["ok"])

        # Publish desktop (PC)
        status, _, _ = self._req(
            "POST",
            "/api/admin/publish/pc",
            pc_exe,
            {
                "Authorization": f"Bearer {self.admin_token}",
                "X-File-Name": "LiteDesk-v3.6.0-win-x64-setup.exe",
                "X-Version-Name": "3.6.0",
                "X-Version-Code": "30600",
                "X-File-SHA256": pc_sha,
            },
        )
        self.assertEqual(status, 200)

        # Verify channel isolation: companion /api/app/latest must still be unavailable
        status, data, _ = self._req(
            "GET", "/api/app/latest", headers={"Authorization": f"Bearer {self.admin_token}"}
        )
        self.assertEqual(status, 200)
        self.assertFalse(json.loads(data)["available"])

        # Verify controller latest & download with litedesk server token
        status, data, _ = self._req(
            "GET",
            "/api/litedesk-mobile/latest",
            headers={"Authorization": f"Bearer {self.litedesk_token}"},
        )
        self.assertEqual(status, 200)
        info = json.loads(data)
        self.assertTrue(info["available"])
        self.assertEqual(info["versionName"], "1.2.0")
        self.assertEqual(info["versionCode"], 6)
        self.assertEqual(info["sha256"], mob_sha)

        status, dl, _ = self._req(
            "GET",
            info["downloadPath"],
            headers={"Authorization": f"Bearer {self.litedesk_token}"},
        )
        self.assertEqual(status, 200)
        self.assertEqual(dl, mob_apk)

        # Verify PC latest
        status, data, _ = self._req(
            "GET",
            "/api/litedesk-pc/latest",
            headers={"Authorization": f"Bearer {self.litedesk_token}"},
        )
        self.assertEqual(status, 200)
        pc_info = json.loads(data)
        self.assertEqual(pc_info["versionName"], "3.6.0")
        self.assertEqual(pc_info["sha256"], pc_sha)


if __name__ == "__main__":
    unittest.main()
