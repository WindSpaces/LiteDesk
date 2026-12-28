# 安全与发布合规规范

完整的安全架构与漏洞反馈流程见根目录 [SECURITY.md](../../SECURITY.md)。

## 仓库与发布安全红线

1. **禁止提交密钥与本机运行态**：`*.jks`、`*.keystore`、`*.pem`、`*.key`、`credentials.json`、`vps-config.json`、`litedesk-runtime.json`、`bridge/data/` 一律留在仓库外，通过环境变量或 CI Secret 注入。
2. **禁止提交编译产物与第三方二进制**：`dist/`、`target/`、`build/`、`.gradle/`、`app/src/main/assets/litedesk/`、`cloudflared.exe`、`frpc.exe` 不进入 Git。
3. **Android 正式发布门禁**（由 `tools/verify-release.ps1` 自动校验）：
   - 严禁未签名 APK 或证书指纹不匹配的 APK；
   - 严禁包名（`com.litedesk.mobile` / `com.antigravity.mobile`）与目标 OTA 渠道错配；
   - 严禁同一包名发布到多个生产 OTA 通道；
   - 严禁在未知 Git Commit 或脏工作区产出正式发布包。
