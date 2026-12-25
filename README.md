# LiteDesk

**轻量、安全、低延迟的自托管跨端远程桌面系统**（Windows 被控端 + Linux 私有信令/中继服务 + Windows Tauri 桌面客户端 + Android 原生客户端）。

全栈采用 **Rust + WebRTC + Tauri 2.0 + React/TypeScript + Kotlin Jetpack Compose** 构建，围绕「默认安全、显式授权、短时可恢复、硬件零拷贝低延迟」设计。

---

## 核心特性

### 1. 超低延迟音视频与硬件零拷贝管线
- **DXGI + GPU 硬编**：DXGI Desktop Duplication 显存抓屏 + 光标合成 + D3D11 GPU BGRA→NV12 色彩转换 + Windows Media Foundation 硬件 H.264 编码（自动调用 NVENC / QSV / AMF，无硬编自动回退软编）。
- **P2P 直连优先 + 私有 TURN 兜底**：优先 STUN/ICE 打洞直连，对称 NAT 下自动切换至自建 `coturn` 中继并动态控码，适配小带宽云服务器。
- **画质 / 帧率自由切换 + 智能稳延迟**：支持 30 / 60 / 90fps 与超清 / 高清 / 标清 / 流畅档位切换，结合实时 RTT/丢包自适应调节，兼顾清晰度与操作跟手度。
- **桌面音频与 5 字节紧凑输入**：WASAPI Loopback 捕获桌面声音 + Rust Opus 编码；高频鼠标移动与按键经 5 字节紧凑二进制包发送。

### 2. 默认安全与显式权限控制（v3.4）
- **最小默认权限**：默认「允许控制」仅授予**查看画面 + 鼠标 + 键盘**；剪贴板、桌面声音、安全文件传输与管理员/UAC 操作默认关闭，须在审批时逐项勾选，并在被控端协议层强制校验。
- **后台原生系统通知与托盘常驻**：Windows 最小化或关闭到托盘后，新连接请求会触发原生 WinRT 系统通知（按会话去重，点击仅唤起主窗并定位高亮审批卡片，不在通知中直接放权）。
- **一次性临时邀请与深链接确认**：支持 `litedesk://invite` 与 HTTPS 邀请二维码/链接，**不含长期密码**；PC 与 Android 冷/热启动扫码或点开链接一律先展示目标设备、服务器、角色、权限摘要与有效期，经用户确认后才发起申请。
- **可信设备权限绑定**：每台可信设备独立持久化角色上限、权限掩码与是否允许无人值守；观看者或受限设备无法借重连或免审批模式提权。
- **短时安全断线恢复**：仅在内存颁发高熵短时恢复令牌（信令服仅存 SHA-256 哈希，支持 1–5 分钟窗口），断线恢复不重复消耗单次邀请、不弹出重复审批；一旦停止、踢出、拒绝或降权即立即吊销。
- **无域名安全连接**：信令服自动生成自签 TLS 证书并输出 SHA-256 指纹，客户端在底层固定校验指纹；密码采用 Argon2id 哈希存储并防爆破限流；媒体与数据通道强制 DTLS-SRTP 加密。

### 3. 跨端体验与安全文件传输
- **受控目录双向文件传输**：默认不开放整盘浏览，仅在被控端明确授权目录后支持分片上传/下载、进度与速度展示、暂停续传和防静默覆盖冲突处理。
- **多端并发与角色协作**：支持多台设备同时观看，单控制者或显式多控协作，被控端可随时一键暂停远端输入、单独禁用鼠标/键盘、降级或踢出任意连接。
- **Android 原生客户端**：Jetpack Compose + Material 3 原生壳 + `WebViewAssetLoader` + OkHttp 证书指纹校验信令桥接；支持触控板/直触模式、双指缩放拖屏、中文输入法上屏，且 360px 竖屏/横屏下所有主要交互目标均 ≥ 44×44px。
- **UAC 与锁屏支持**：通过 `litedesk-service`（Windows `LocalSystem` 服务）拉起高权限被控进程，支持管理员弹窗与安全桌面操作。

---

## 仓库结构

```text
LiteDesk/
├── crates/
│   ├── protocol/          # 信令 JSON 协议、权限掩码、5 字节输入包与分片文件帧
│   ├── server/            # Linux/Windows 轻量信令服、临时邀请校验、TURN 临时凭证签发
│   ├── host-agent/        # Windows 被控端（DXGI 抓屏、硬件 H.264、WASAPI、输入注入、文件传输）
│   └── host-service/      # Windows LocalSystem 服务守护（UAC / 锁屏控制）
├── client/                # Tauri 2.0 桌面客户端 + React/TypeScript 前端（同步供 Android WebView 复用）
├── android/               # Android 原生控制器 App（Kotlin + Jetpack Compose + Material 3）
├── deploy/                # Linux 服务端一键安装脚本、coturn 模板、OTA 服务与防火墙规则模板
├── .github/workflows/     # 干净环境 CI（前端构建、Rust 全量闭环测试、Tauri & Android 测试）
├── build-pc-client.ps1    # Windows 一键编译打包脚本（输出 NSIS 安装包、便携版与构建溯源清单）
├── start-local-demo.ps1   # Windows 本机一键联调脚本
├── .nvmrc                 # 固定 Node.js LTS 版本声明
├── LICENSE                # MIT License
└── SECURITY.md            # 安全架构与漏洞披露说明
```

---

## 快速开始

### 环境要求
- **Rust**：stable 工具链（`cargo` / `rustc`）
- **Node.js**：`>= 20 LTS`（推荐见 [`.nvmrc`](.nvmrc) 中的 `22.14.0`）
- **Android 构建（可选）**：JDK 17 + Android SDK（API 35）

### 1. 本机快速联调（Windows）

```powershell
# 1. 编译信令服与被控端
cargo build --release -p litedesk-server -p litedesk-host

# 2. 一键启动本机演示环境（信令服 127.0.0.1:9443 + 被控端）
.\start-local-demo.ps1

# 3. 启动桌面客户端开发模式
cd client
npm ci
npm run tauri dev
```

### 2. 部署私有 Linux 信令与中继服务器

```bash
# 在 Linux 服务器编译 litedesk-server
cargo build --release -p litedesk-server

# 运行一键初始化脚本（自动配置 systemd 与 coturn 临时凭证）
chmod +x deploy/setup-linux-server.sh
sudo ./deploy/setup-linux-server.sh <你的服务器公网IP或域名>

# 将编译产物部署至 /opt/litedesk/litedesk-server 并启动
sudo cp target/release/litedesk-server /opt/litedesk/litedesk-server
sudo systemctl enable --now litedesk-server
journalctl -u litedesk-server -n 30
```

防火墙 / 安全组建议放行端口（亦见 `deploy/lighthouse-firewall-rules.csv`）：
- `TCP 9443`：WSS 信令服务
- `TCP/UDP 3478`：STUN / TURN 中继
- `UDP 49152-49252`：TURN 媒体中继端口段

### 3. 打包 Windows 桌面客户端

```powershell
# 干净构建：自动执行类型检查、Rust/Tauri 单元测试、编译 litedesk-host.exe 并生成 NSIS 安装包与溯源清单
.\build-pc-client.ps1 -NoCloudPreset -SkipCloudUpload
```

产物输出在 `dist/`：
- `LiteDesk-v<version>-win-x64-setup.exe`
- `LiteDesk-v<version>-win-x64-portable.exe`
- `build-provenance-v<version>.json`（包含提交哈希、工具链版本、测试状态与 SHA-256）

### 4. 构建 Android 客户端

```powershell
cd android

# 运行单元测试并打包（默认自动同步构建干净的前端 WebView 资产）
.\build-apk.ps1
```

如需构建**已签名正式版 APK**，请通过环境变量传入签名信息（切勿将 keystore 或密码提交到仓库）：

```powershell
$env:LITEDESK_KEYSTORE_PATH  = "keystore/release.jks"
$env:LITEDESK_STORE_PASSWORD = "<your-store-password>"
$env:LITEDESK_KEY_ALIAS      = "<your-key-alias>"
$env:LITEDESK_KEY_PASSWORD   = "<your-key-password>"
.\build-apk.ps1
```

---

## 运行自动化测试

```powershell
# 1. 前端 TypeScript 类型检查与构建
cd client
npm ci
npx tsc --noEmit
npm run build
cd ..

# 2. Rust 工作区单元测试 + 跨模块真进程 WebRTC 闭环集成测试
$env:LITEDESK_SUPPRESS_TOAST = "1"
cargo test --workspace

# 3. Tauri 桌面壳单元测试（托盘/Toast/协议/凭据存储）
cargo test --manifest-path client/src-tauri/Cargo.toml --lib

# 4. Android Kotlin 单元测试
cd android
.\gradlew.bat :app:testDebugUnitTest
```

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。安全设计与漏洞反馈请参阅 [SECURITY.md](SECURITY.md)。
