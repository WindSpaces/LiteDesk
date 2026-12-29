# 发布流水线与 GitHub Actions 说明

## 1. GitHub Actions 工作流（单一事实源）

正式工作流直接维护在仓库根目录 `.github/workflows/` 下，不再保留重复副本模板：

- **[ci.yml](../../.github/workflows/ci.yml)**（持续验证流水线）：
  - 在推送到 `main` 和创建 Pull Request 时自动触发；
  - 基于路径过滤按需触发受影响任务：修改 `crates/`、`web/remote-ui/` 或 `android/` 时验证桌面端和两个 Android App；修改单个产品或 Python 服务时仅运行受影响任务；
  - 全部 Rust 检查/测试使用 `--locked`，前端使用 `npm ci`，并运行 `tools/test-release-guards.ps1` 与 Python 单测。
- **[release.yml](../../.github/workflows/release.yml)**（受控正式发布流水线）：
  - 仅由产品发布标签（`desktop-v*`、`android-controller-v*`、`android-companion-v*`）或受保护的 `workflow_dispatch` 手动触发；
  - 使用最小 `permissions` 与受保护环境 `production-release`；
  - 生产签名密钥仅通过 GitHub Environment Secrets 注入，正式发布前强制执行 `tools/package.ps1` 与 `tools/verify-release.ps1`（分包名校验正式证书 SHA-256）；任意门禁失败即中止，不创建 GitHub Release。

> 权限提示：若本地推送 `.github/workflows/*.yml` 时提示 OAuth Token 缺少 `workflow` 作用域，请在终端执行一次 `gh auth refresh -s workflow` 完成授权后再推送，即可在 GitHub Actions 面板正式启用。

## 2. 受保护环境 `production-release` 所需 Secrets

| Secret 名称 | 用途 |
| :--- | :--- |
| `LITEDESK_KEYSTORE_B64` | `com.litedesk.mobile` 正式发布 `.jks` 的 Base64 编码 |
| `LITEDESK_STORE_PASSWORD` / `LITEDESK_KEY_ALIAS` / `LITEDESK_KEY_PASSWORD` | `com.litedesk.mobile` 密钥库凭据 |
| `LITEDESK_RELEASE_CERT_SHA256` | `com.litedesk.mobile` 固定证书 SHA-256 指纹 |
| `AGY_KEYSTORE_B64` | `com.antigravity.mobile` 正式发布 `.jks` 的 Base64 编码 |
| `AGY_STORE_PASSWORD` / `AGY_KEY_ALIAS` / `AGY_KEY_PASSWORD` | `com.antigravity.mobile` 密钥库凭据 |
| `ANTIGRAVITY_RELEASE_CERT_SHA256` | `com.antigravity.mobile` 固定证书 SHA-256 指纹 |

## 3. 本地统一打包与门禁校验命令

```powershell
# 1. 注入本机仓库外私密签名环境变量（切勿提交至 Git）
#    LITEDESK_KEYSTORE_PATH / LITEDESK_STORE_PASSWORD / LITEDESK_KEY_ALIAS / LITEDESK_KEY_PASSWORD
#    AGY_KEYSTORE_PATH      / AGY_STORE_PASSWORD      / AGY_KEY_ALIAS      / AGY_KEY_PASSWORD
#    LITEDESK_RELEASE_CERT_SHA256 / ANTIGRAVITY_RELEASE_CERT_SHA256

# 2. 一次构建共享 web/remote-ui 并打包指定目标
.\tools\package.ps1 -Targets desktop,android-controller,android-companion -NoCloudPreset -Changelog "Release notes"

# 3. 发布前六项强制安全门禁校验（校验签名、双证书指纹、包名、版本、Git 干净度与 SHA-256）
.\tools\verify-release.ps1 -ManifestPath dist\release-manifest.json

# 4. 运行自动化构建与门禁回归测试
.\tools\test-release-guards.ps1
```
