# LiteDesk Monorepo 架构与治理说明

版本：3.0  
迁移基线标签：`pre-monorepo-v3.5.4`

## 1. 设计目标

`WindSpaces/LiteDesk` 作为唯一主仓库，采用「多产品、共享核心」的 monorepo 结构：

- **两个独立 Android 产品、共享显式声明的 Kotlin 模块**：
  - `apps/android-controller`（`com.litedesk.mobile`）：专注远程控制、手机免 Root 被控共享、游戏模式与实体手柄，保持最小权限与简洁体积。
  - `apps/android-companion`（`com.antigravity.mobile`）：保留 Antigravity 官方入口、扫码配对、伴侣桥接与远程控制能力。
  - `android/remote-core` 仅保留纯共享协议常量与基础模型；两个 App 按需显式依赖 `:invite`、`:webview-bridge`、`:gamepad`、`:updater`（伴侣端不暴露 `:updater`）。
- **WebView 远控前端只构建一次**：`web/remote-ui` 产出一次生产包，同时供给 Windows 桌面壳（`apps/desktop`）与两个 Android App，并在发布清单记录同一份 `webBundleSha256`。
- **可复现依赖与统一门禁**：`Cargo.lock`、`apps/desktop/Cargo.lock` 与 `web/remote-ui/package-lock.json` 全部纳入 Git 锁定构建；通过 `tools/package.ps1`、`tools/verify-release.ps1` 与 `tools/test-release-guards.ps1` 强制校验签名、双产品证书指纹、包名、版本、Git 干净状态、SHA-256 及 OTA 通道隔离。

## 2. 仓库目录结构

```text
LiteDesk/
├─ .github/workflows/              # 持续验证 (ci.yml) 与受控正式发布 (release.yml) 单一事实源
├─ crates/                         # Rust 核心：protocol / server / host-agent / host-service
├─ Cargo.lock                      # Rust 工作区锁文件（--locked 复现构建）
├─ web/
│  └─ remote-ui/                   # 共享 React/TypeScript WebRTC 远控前端（只构建一次）
├─ apps/
│  ├─ desktop/                     # Windows Tauri 2.0 桌面壳（含独立 Cargo.lock）
│  ├─ android-controller/          # 独立纯远程控制 App (com.litedesk.mobile)
│  └─ android-companion/           # Antigravity 伴侣 App (com.antigravity.mobile)
├─ android/                        # 共享 Android Kotlin 核心模块（按需显式依赖）
│  ├─ remote-core/                 # 纯共享常量与轻量模型（不做全量 api 聚合）
│  ├─ invite/                      # 邀请链接、权限校验与分享文本解析（唯一实现）
│  ├─ webview-bridge/              # WebViewAssetLoader / OkHttp 证书指纹固定 / JS 信令与下载桥
│  ├─ gamepad/                     # 通用蓝牙/USB 实体手柄适配与震动回传
│  └─ updater/                     # 云端 OTA 检查更新、流式下载与 SHA-256 校验
├─ services/
│  ├─ antigravity-bridge/          # 设备级作用域配对、桥接服务与单元测试
│  └─ ota-server/                  # 多产品统一云端 OTA 服务与安全单测
├─ deploy/                         # Linux 信令/coturn 部署脚本与防火墙模板
├─ tools/
│  ├─ package.ps1                  # 统一构建脚本（前端一次构建 + 多端打包 + 统一清单）
│  ├─ verify-release.ps1           # 发布前六项强制安全门禁校验（支持分包名双证书指纹固定）
│  └─ test-release-guards.ps1      # 自动化构建/签名门禁回归测试
└─ docs/                           # 架构、产品矩阵、安全与发布说明
```

## 3. 已完成的迁移与治理项 vs 后续可选演进项

### 已完成（当前基线）
- 三端目录收敛与 Git 历史保留（`pre-monorepo-v3.5.4`）。
- 共享前端 `web/remote-ui` 单次构建与 `webBundleSha256` 跨端一致校验。
- `android/remote-core` 依赖收窄（`ARCH-04`）及 Companion 邀请转发包装清理（`ARCH-05`）。
- 单项目与统一 Android 打包脚本全部强制拒绝未签名 Release（`REL-01`），双产品证书指纹分离校验。
- 双 Rust `Cargo.lock` 与前端 `package-lock.json` 全量锁定（`REL-02`），旧忽略规则与生成 Schema 清理（`CLEAN-01`）。
- 桥接默认更新目录修复为仓库根 `dist/`（`PATH-01`）及设备级最小权限作用域与单设备吊销（`BRIDGE-05`）。
- `.github/workflows/ci.yml` 与 `.github/workflows/release.yml` 单一事实源工作流就绪（`CI-01` / `CI-02`）。

### 后续可选演进项（按需评估，不强行抽象）
- **二维码扫描 UI**：待两款 Android App 的扫码主题、相机权限提示与业务流长期稳定后再评估是否抽取公共 Compose 模块。
- **WebView 容器组件**：保留各自壳层导航与工具栏差异，仅在底层桥接协议变化时同步修改 `android/webview-bridge`。
- **生产 OTA 统一收口**：生产环境默认以 `services/ota-server` 为唯一云端 OTA 源，桥接服务仅保留局域网/本地测试兼容更新入口。
