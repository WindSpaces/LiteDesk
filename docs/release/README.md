# 发布流水线与 CI 说明

## 统一构建与校验工具

```powershell
# 1. 一次构建共享 web/remote-ui 并打包指定目标（可多选：desktop, android-controller, android-companion）
.\tools\package.ps1 -Targets desktop,android-controller,android-companion -NoCloudPreset

# 2. 发布前强制门禁校验（校验签名、证书指纹、包名、版本、Git 提交与 SHA-256）
.\tools\verify-release.ps1 -ManifestPath dist\release-manifest.json
```

## GitHub Actions CI 配置

本目录已提供按改动路径触发的多任务 CI 模板：[github-actions-ci.yml](./github-actions-ci.yml)。

> 若当前本地 `gh` OAuth Token 未包含 `workflow` 权限，请在执行 `gh auth refresh -s workflow` 后将其复制到 `.github/workflows/ci.yml` 提交，即可自动启用 GitHub Actions 流水线。
