# LiteDesk

**轻量、安全、低延迟的自托管跨端远程桌面与远程游戏系统（多产品、共享核心 Monorepo）**

一个主仓库统一维护：
- **Rust 核心层（`crates/` + 根目录 `Cargo.lock`）**：信令服务、Windows DXGI/硬编被控端、LocalSystem 守护服务、二进制控制协议。
- **共享远控前端（`web/remote-ui/`）**：React/TypeScript WebRTC 远控画布，**只构建一次**，供桌面端与两个 Android App 复用。
- **Windows 桌面端（`apps/desktop/` + 独立 `Cargo.lock`）**：Tauri 2.0 桌面壳（原生游戏锁定、Win 键底层钩子、托盘通知、安全文件传输）。
- **独立纯远程控制 Android App（`apps/android-controller/`，`com.litedesk.mobile`）**：PC↔手机双向控制、免 Root 手机被控、游戏模式、通用实体手柄与独立 OTA 通道。
- **Antigravity 伴侣 Android App（`apps/android-companion/`，`com.antigravity.mobile`）**：官方入口、扫码配对、伴侣桥接与远程控制（与独立端包名隔离，可同机共存）。
- **共享 Android Kotlin 核心（`android/`）**：`remote-core`（纯共享模型）、`invite`、`webview-bridge`、`gamepad`、`updater`（由各 App 按需显式声明依赖）。
- **云端与本地服务（`services/`）**：多产品统一 OTA 服务（`services/ota-server/`）与设备级最小权限桥接服务（`services/antigravity-bridge/`）。

---

## 核心特性

### 1. 超低延迟音视频与硬件零拷贝管线
- **DXGI + GPU 硬编**：DXGI Desktop Duplication 显存抓屏 + 光标合成 + D3D11 GPU BGRA→NV12 色彩转换 + Windows Media Foundation 硬件 H.264 编码（自动调用 NVENC / QSV / AMF，无硬编自动回退软编）。
- **P2P 直连优先 + 私有 TURN 兜底**：优先 STUN/ICE 打洞直连，对称 NAT 下自动切换至自建 `coturn` 中继并动态控码，适配小带宽云服务器。
- **画质 / 帧率自由切换 + 智能稳延迟**：支持 30 / 60 / 90fps 与超清 / 高清 / 标清 / 流畅档位切换，结合实时 RTT/丢包自适应调节。
- **桌面音频与紧凑二进制输入**：WASAPI Loopback 捕获桌面声音 + Rust Opus 编码；高频鼠标移动与 16 字节手柄状态经快速通道发送，被控端内置非阻塞最小按压保底（28ms），防止网络合包造成游戏丢帧。

### 2. PC↔Android 双向远程控制与双产品矩阵
- **独立纯控制 App（`apps/android-controller` / `com.litedesk.mobile`）**：最小权限、`arm64-v8a` 精简架构，支持电脑远程控制手机（免 Root `MediaProjection` + `AccessibilityService`）与独立 OTA 通道 `/api/litedesk-mobile/latest`。
- **Antigravity 伴侣 App（`apps/android-companion` / `com.antigravity.mobile`）**：集成官方入口与桌面桥接，显式复用 `:remote-core`、`:invite`、`:webview-bridge`、`:gamepad` 与共享 `web/remote-ui` 前端，独立 OTA 通道 `/api/app/latest`。

### 3. 游戏模式、实体手柄适配、防视角乱飘与 PC 独占键鼠
- **智能游戏菜单直点（防视角偏移）**：被控端实时检测系统光标显隐（`<10ms` 推送 `CursorState`）；游戏内打开背包/设置呼出鼠标指针时自动切为精确直点模式，配合 160ms 状态切换保护与 7px 滑屏死区，彻底避免点击菜单触发视角甩飞，并支持快捷 `Alt 指针` 切换。
- **手机端游戏模式**：左侧动态浮现 WASD 摇杆 + 外环自动 Shift 冲刺 + 右侧滑屏 3D 视角控制，内置 4 套游戏预设与居中「⚙ 游戏设置」改键弹窗，虚拟键 65ms 按压保底确保左键/E/Q/F 稳定触发。
- **通用实体手柄适配**：支持蓝牙 / USB-OTG Xbox、PS DualSense/DS4、Switch Pro 及第三方手柄；Windows 被控端自动检测 ViGEmBus 实现原生 Xbox 360 虚拟手柄透传与震动回传，未安装驱动时自动回退免驱键鼠映射。
- **PC 端原生游戏锁定与系统键独占**：`Pointer Lock` + Win32 `ClipCursor` 防止鼠标划出窗口，独立线程 `WH_KEYBOARD_LL` 独占拦截左/右 `Win` 键，焦点在远程窗口时按 `Win` 仅作用于远端电脑（`Ctrl + Alt` 随时释放）。

### 4. 默认安全、设备级权限与发布门禁
- **最小默认权限**：默认「允许控制」仅授予**查看画面 + 鼠标 + 键盘**；剪贴板、桌面声音、安全文件传输与 UAC 管理员操作默认关闭，须审批显式勾选并在被控端强制校验。
- **设备级桥接配对与单设备吊销**：桥接服务按设备签发独立作用域令牌（`chat`、`tools`、`workspace`、`remote`、`updates`），不下发长期远控主机密码或全局服务器 Token，支持电脑端审计最近使用时间并随时单独吊销单台设备。
- **全链路发布门禁**：单项目与统一 Android 打包脚本均强制拒绝未签名 Release，`tools/verify-release.ps1` 强制校验 Git 干净度、双产品证书指纹、包名、版本、共享前端哈希与 OTA 通道隔离。

---

## 仓库结构

```text
LiteDesk/
├── .github/workflows/             # 持续验证 (ci.yml) 与受控正式发布 (release.yml)
├── Cargo.lock                     # Rust 核心工作区锁文件
├── crates/
│   ├── protocol/                  # 信令 JSON 协议、权限掩码、5B 鼠标 / 16B 手柄二进制帧、光标状态、分片文件协议
│   ├── server/                    # Linux/Windows 轻量信令服、临时邀请校验、TURN 临时凭证签发
│   ├── host-agent/                # Windows 被控端（DXGI 抓屏、硬编 H.264、WASAPI、ViGEmBus、光标追踪、输入防抖）
│   └── host-service/              # Windows LocalSystem 服务守护（UAC / 锁屏控制）
├── web/
│   └── remote-ui/                 # 共享 React/TypeScript 远控前端（只构建一次，桌面端与双 Android 复用）
├── apps/
│   ├── desktop/                   # Windows Tauri 2.0 桌面客户端壳（含独立 Cargo.lock）
│   ├── android-controller/        # 独立纯远程控制 App (com.litedesk.mobile)
│   └── android-companion/         # Antigravity 伴侣 App (com.antigravity.mobile)
├── android/                       # 共享 Android Kotlin 核心库模块（按需显式声明依赖）
│   ├── remote-core/               # 纯共享协议常量与基础模型
│   ├── invite/                    # 邀请链接校验与分享文本解析（唯一实现）
│   ├── webview-bridge/            # WebView 资产加载、OkHttp 证书指纹固定、JS 信令与下载桥
│   ├── gamepad/                   # 通用实体手柄映射与震动回传
│   └── updater/                   # 云端 OTA 检查更新、流式下载与 SHA-256 校验
├── services/
│   ├── antigravity-bridge/        # 设备级作用域桥接服务与单元测试
│   └── ota-server/                # 多产品统一云端 OTA 服务与单元测试
├── deploy/                        # Linux 服务端一键安装脚本、coturn 模板与防火墙规则模板
├── tools/
│   ├── package.ps1                # 统一打包入口（共享前端单次构建 + 多端打包 + 统一发布清单）
│   ├── verify-release.ps1         # 发布前六项强制安全门禁校验（支持双产品证书指纹固定）
│   └── test-release-guards.ps1    # 自动化构建/签名门禁回归测试
├── docs/                          # 架构说明、产品矩阵、安全规范与发布流水线说明
├── build-pc-client.ps1            # Windows 桌面端锁定构建脚本
├── start-local-demo.ps1           # Windows 本机一键联调脚本
├── .nvmrc                         # 固定 Node.js LTS 版本声明
├── LICENSE                        # MIT License
└── SECURITY.md                    # 安全架构与漏洞披露说明
```

专题文档：
- [Monorepo 架构与治理说明](docs/architecture/monorepo-structure.md)
- [产品矩阵、使用场景与深链接约定](docs/products/README.md)
- [安全与发布合规规范](docs/security/README.md)
- [发布流水线与 GitHub Actions 说明](docs/release/README.md)

---

## 快速开始

### 环境要求
- **Rust**：stable 工具链（`cargo` / `rustc`）
- **Node.js**：`>= 20 LTS`（推荐见 [`.nvmrc`](.nvmrc)）
- **Android 构建（可选）**：JDK 17 + Android SDK（API 35）
- **Python 3.10+（可选）**：运行 `services/ota-server` 或 `services/antigravity-bridge` 与测试
- **Windows 原生 Xbox 手柄透传（可选）**：在被控电脑安装 [ViGEmBus](https://github.com/nefarius/ViGEmBus) 驱动

### 1. 本机快速联调（Windows）

```powershell
# 1. 使用锁文件编译信令服与被控端
cargo build --locked --release -p litedesk-server -p litedesk-host

# 2. 启动本机演示环境（信令服 127.0.0.1:9443 + 被控端 + 桌面客户端）
.\start-local-demo.ps1

# 3. 桌面客户端前端/Tauri 开发热重载
cd web\remote-ui; npm ci; cd ..\..\apps\desktop
..\..\web\remote-ui\node_modules\.bin\tauri.cmd dev
```

### 2. 部署私有 Linux 信令与中继服务器

```bash
cargo build --locked --release -p litedesk-server
chmod +x deploy/setup-linux-server.sh
sudo ./deploy/setup-linux-server.sh <你的服务器公网IP或域名>

sudo cp target/release/litedesk-server /opt/litedesk/litedesk-server
sudo systemctl enable --now litedesk-server
journalctl -u litedesk-server -n 30
```

建议放行端口（亦见 `deploy/lighthouse-firewall-rules.csv`）：
- `TCP 9443`：WSS 信令服务
- `TCP/UDP 3478`：STUN / TURN 中继
- `UDP 49152-49252`：TURN 媒体中继端口段
- `TCP 8765`（可选）：自托管多端 OTA 更新服务（`services/ota-server/ota_server.py`）

### 3. 统一构建打包与发布门禁校验

Android 正式签名凭据通过环境变量注入（严禁提交 keystore 或密码到仓库；两款 App 各自独立证书）：

```powershell
# 独立纯远程控制端 (com.litedesk.mobile)
$env:LITEDESK_KEYSTORE_PATH       = "<path-to-litedesk-release.jks>"
$env:LITEDESK_STORE_PASSWORD      = "<store-password>"
$env:LITEDESK_KEY_ALIAS           = "<key-alias>"
$env:LITEDESK_KEY_PASSWORD        = "<key-password>"
$env:LITEDESK_RELEASE_CERT_SHA256 = "<expected-litedesk-cert-sha256>"

# Antigravity 伴侣端 (com.antigravity.mobile)
$env:AGY_KEYSTORE_PATH               = "<path-to-antigravity-release.jks>"
$env:AGY_STORE_PASSWORD              = "<store-password>"
$env:AGY_KEY_ALIAS                   = "<key-alias>"
$env:AGY_KEY_PASSWORD                = "<key-password>"
$env:ANTIGRAVITY_RELEASE_CERT_SHA256 = "<expected-antigravity-cert-sha256>"

# 一次构建共享 web/remote-ui，复用同一份前端包产出多端制品与统一 release-manifest.json
.\tools\package.ps1 -Targets desktop,android-controller,android-companion -NoCloudPreset -Changelog "Release notes"

# 正式发布前执行六项强制门禁校验（未签名或证书不匹配直接阻断）
.\tools\verify-release.ps1 -ManifestPath dist\release-manifest.json
```

> 本地无签名调试包必须显式使用 `-AllowUnsignedDev`（仅输出 `*-dev-unsigned.apk`，不可作为正式发布包）。

---

## 运行全量自动化测试

```powershell
# 1. 共享前端 TypeScript 检查与构建
cd web\remote-ui; npm ci; npx tsc --noEmit; npm run build; cd ..\..

# 2. Rust 核心工作区单测 + 跨模块 WebRTC 闭环测试（锁定依赖）
$env:LITEDESK_SUPPRESS_TOAST = "1"
cargo test --locked --workspace

# 3. Windows 桌面壳（apps/desktop）单元测试（锁定依赖）
cargo test --locked --manifest-path apps/desktop/Cargo.toml --lib

# 4. 独立纯控制 Android App + 共享 Kotlin 更新模块单测
cd apps\android-controller; .\gradlew.bat :updater:testDebugUnitTest :app:testDebugUnitTest --no-daemon; cd ..\..

# 5. Antigravity 伴侣 Android App 单元测试
cd apps\android-companion; .\gradlew.bat :app:testDebugUnitTest --no-daemon; cd ..\..

# 6. Python 服务端单元测试（OTA 服务 + 设备级权限桥接服务）
python -m unittest discover -s services/ota-server -p "test_*.py" -v
python -m unittest discover -s services/antigravity-bridge -p "test_*.py" -v

# 7. 发布与签名安全门禁自动化回归测试
.\tools\test-release-guards.ps1
```

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。安全设计与漏洞反馈请参阅 [SECURITY.md](SECURITY.md)。
