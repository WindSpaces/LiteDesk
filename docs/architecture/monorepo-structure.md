# LiteDesk Monorepo 架构与三端合并说明

版本：1.0  
迁移基线标签：`pre-monorepo-v3.5.4`

## 1. 设计目标

`WindSpaces/LiteDesk` 作为唯一主仓库，采用「多产品、共享核心」的 monorepo 结构：

- **两个独立 Android 产品、共享同一套 Kotlin 远控核心**：
  - `apps/android-controller`（`com.litedesk.mobile`）：专注远程控制、手机免 Root 被控共享、游戏模式与实体手柄，保持最小权限与简洁体积。
  - `apps/android-companion`（`com.antigravity.mobile`）：保留 Antigravity 官方入口、扫码配对、伴侣桥接与远程控制能力。
  - 两者包名不同，可同机共存、独立发版、独立 OTA 通道，但共用 `android/` 下的共享 Kotlin 库模块与同一份 `web/remote-ui` 前端构建产物。
- **WebView 远控前端只构建一次**：`web/remote-ui` 产出一次生产包，同时供给 Windows 桌面壳（`apps/desktop`）与两个 Android App，并在发布清单记录同一份 `webBundleSha256`。
- **统一发布与安全校验**：通过 `tools/package.ps1` 与 `tools/verify-release.ps1` 强制校验签名、包名、版本、Git 干净状态、SHA-256 及 OTA 通道隔离。

## 2. 仓库目录结构

```text
LiteDesk/
├─ crates/                         # Rust 核心：protocol / server / host-agent / host-service
├─ web/
│  └─ remote-ui/                   # 共享 React/TypeScript WebRTC 远控前端（只构建一次）
├─ apps/
│  ├─ desktop/                     # Windows Tauri 2.0 桌面壳（含 Win 键钩子 / ClipCursor）
│  ├─ android-controller/          # 独立纯远程控制 App (com.litedesk.mobile)
│  └─ android-companion/           # Antigravity 伴侣 App (com.antigravity.mobile)
├─ android/                        # 共享 Android Kotlin 多模块核心 (Gradle Composite Build)
│  ├─ remote-core/                 # 聚合门面模块与共享模型
│  ├─ invite/                      # 邀请链接与权限解析校验
│  ├─ webview-bridge/              # WebViewAssetLoader / OkHttp 证书指纹固定 / JS 信令与下载桥
│  ├─ gamepad/                     # 通用蓝牙/USB 实体手柄适配与震动回传
│  └─ updater/                     # 云端 OTA 检查更新、流式下载与 SHA-256 校验
├─ services/
│  ├─ antigravity-bridge/          # Antigravity 桌面桥接服务与测试
│  └─ ota-server/                  # 多产品统一云端 OTA 服务与安全单测
├─ deploy/                         # Linux 信令/coturn 部署脚本与防火墙模板
├─ tools/
│  ├─ package.ps1                  # 统一构建脚本（前端一次构建 + 多端打包 + 统一清单）
│  └─ verify-release.ps1           # 发布前六项强制安全门禁校验
└─ docs/                           # 架构、产品矩阵、安全与发布文档
```

## 3. 外部来源导入记录（快照溯源）

| 来源目录 | 导入目标 | 原版本 | 导入日期 | 处理说明 |
| :--- | :--- | :--- | :--- | :--- |
| `LiteDesk/android-litedesk` | `apps/android-controller` | `v1.1.3` (`code 5`) | 2026-12-28 | `git mv` 保留完整历史，作为 `com.litedesk.mobile` 唯一源码 |
| `LiteDesk/android` | `apps/android-companion` | `v3.5.4` (`code 24`) | 2026-12-28 | 经与 `AntigravityMobile` 三方对比确认业务代码一致（仅保留已脱敏占位符），`git mv` 保留历史 |
| `AntigravityMobile/bridge` | `services/antigravity-bridge` | `v3.0.0` | 2026-12-28 | 仅导入 Python 服务、静态页与测试，已脱敏本机路径并排除 `data/` 与第三方二进制 |
| `LiteDesk/deploy/ota_server.py` | `services/ota-server/ota_server.py` | `v3.1.0` | 2026-12-28 | `git mv` 保留历史并补充单元测试 `test_ota_server.py` |
| `LiteDesk/client` | `web/remote-ui` + `apps/desktop` | `v3.5.4` | 2026-12-28 | `git mv` 拆分为共享 Web 前端与 Tauri 桌面外壳 |
