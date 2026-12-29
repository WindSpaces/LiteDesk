# 安全与发布合规规范

完整的安全架构与漏洞披露流程见根目录 [SECURITY.md](../../SECURITY.md)。

## 1. 仓库与构建安全红线

1. **禁止提交密钥与本机运行态**：`*.jks`、`*.keystore`、`*.pem`、`*.key`、`credentials.json`、`vps-config.json`、`litedesk-runtime.json`、`devices.json`、`services/*/data/` 一律留在仓库外，通过环境变量或受保护的 CI Secret 注入。
2. **禁止提交编译产物与第三方二进制**：`dist/`、`target/`、`build/`、`.gradle/`、`apps/desktop/gen/schemas/`、`app/src/main/assets/litedesk/`、`cloudflared.exe`、`frpc.exe` 不进入 Git。
3. **锁文件强制复现**：根 `Cargo.lock`、`apps/desktop/Cargo.lock` 与 `web/remote-ui/package-lock.json` 纳入版本控制，CI 与正式构建统一使用 `--locked` / `npm ci`。

## 2. Android 正式发布门禁（REL-01 + verify-release.ps1）

- **单项目脚本防呆**：`apps/android-controller/build-apk.ps1` 与 `apps/android-companion/build-apk.ps1` 找不到已签名 `app-release.apk` 时立即报错退出，绝不将未签名包复制为 `*-release.apk`；本地调试未签名包须显式传 `-AllowUnsignedDev` 且仅产出 `*-dev-unsigned.apk`。
- **分包名证书指纹固定**：两个 Android 产品使用各自独立签名证书，`tools/verify-release.ps1` 通过 `LITEDESK_RELEASE_CERT_SHA256`（`com.litedesk.mobile`）与 `ANTIGRAVITY_RELEASE_CERT_SHA256`（`com.antigravity.mobile`）按包名分别校验 `apksigner` 证书指纹。
- **六项强制门禁**：校验有效 Git Commit 与干净工作区、单测未跳过、包名/版本/源码声明一致、OTA 通道 1:1 隔离、共享前端 `webBundleSha256` 与产物哈希一致、APK 签名及证书指纹匹配。

## 3. 桥接服务设备级最小权限模型（BRIDGE-05）

- 每次配对通过电脑本机回环接口 `POST /api/local/devices` 签发独立设备 ID 与独立 Token（磁盘 `devices.json` 仅保存 SHA-256 哈希，不落盘明文）。
- 权限严格按 `chat`、`tools`、`workspace`、`remote`、`updates` 五个作用域隔离（默认最小权限仅授予 `chat` + `updates`）；未授予 `tools` 权限的设备仅允许 `plan` 只读会话。
- `/api/remote-desktop/info` 永不下发长期 LiteDesk 主机密码或全局 `serverToken`（`credentialsRedacted: true`）。
- 电脑端 `GET /api/local/devices` 可审计各设备最近使用时间（`lastUsedAt`），`DELETE /api/local/devices/<deviceId>` 单设备吊销立即阻断该设备的 HTTP、SSE、WebSocket 代理、下载与远控入口，不影响其他已配对设备。
