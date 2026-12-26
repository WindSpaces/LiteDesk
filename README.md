# LiteDesk

**轻量、安全、低延迟的自托管跨端远程桌面与远程游戏系统**（Windows 被控端 + Linux 私有信令/中继服务 + Windows Tauri 桌面客户端 + **独立纯远程控制 Android 客户端 `android-litedesk`** + Android 伴侣端 `android`）。

全栈采用 **Rust + WebRTC + Tauri 2.0 + React/TypeScript + Kotlin Jetpack Compose** 构建，围绕「默认安全、显式授权、PC↔手机双向控制、游戏模式与手柄适配、硬件零拷贝低延迟」设计。

---

## 核心特性

### 1. 超低延迟音视频与硬件零拷贝管线
- **DXGI + GPU 硬编**：DXGI Desktop Duplication 显存抓屏 + 光标合成 + D3D11 GPU BGRA→NV12 色彩转换 + Windows Media Foundation 硬件 H.264 编码（自动调用 NVENC / QSV / AMF，无硬编自动回退软编）。
- **P2P 直连优先 + 私有 TURN 兜底**：优先 STUN/ICE 打洞直连，对称 NAT 下自动切换至自建 `coturn` 中继并动态控码，适配小带宽云服务器。
- **画质 / 帧率自由切换 + 智能稳延迟**：支持 30 / 60 / 90fps 与超清 / 高清 / 标清 / 流畅档位切换，结合实时 RTT/丢包自适应调节。
- **桌面音频与紧凑二进制输入**：WASAPI Loopback 捕获桌面声音 + Rust Opus 编码；高频鼠标移动与 16 字节手柄状态经快速通道发送，被控端内置非阻塞最小按压保底（28ms），防止网络合包造成游戏丢帧。

### 2. PC↔Android 双向远程控制与独立纯控制 App（`android-litedesk/`）
- **独立纯远程控制 App（`com.litedesk.mobile`）**：聚焦远程控制与被控共享，采用 `arm64-v8a` 精简架构（安装包约 15 MB），与 `android/` 伴侣端互不冲突、可并存安装。
- **电脑远程控制手机（免 Root）**：基于 Android `MediaProjection` + 原生 WebRTC 硬件 H.264 推流 + `AccessibilityService` 注入点击/滑动/返回/主页/多任务/通知栏操作；支持一次性邀请二维码、Argon2id 密码验证、连入审批与一键暂停输入。
- **内置云端 OTA 检查更新**：支持 App 启动静默检查、设置页下载进度条、SHA-256 完整性校验与系统安装器一键升级（配套 `deploy/ota_server.py v3.1.0` 独立通道 `/api/litedesk-mobile/*`）。

### 3. 游戏模式、实体手柄适配与 PC 独占键鼠（v3.5）
- **手机端游戏模式（参考 UU 远程交互）**：
  - 左侧动态浮现 WASD 摇杆 + 外环自动 Shift 冲刺 + 右侧滑屏 3D 视角控制。
  - 内置 4 套开箱即用预设（`FPS 射击`、`动作 RPG`、`MOBA / 策略`、`极简 WASD`），所有虚拟技能键均带 `65ms` 最小按压保底与高频连点保护，确保左键/E/Q/F 等单点技能 100% 触发。
  - 键位自定义整合于「⚙ 游戏设置」居中弹窗，支持新增/删除自定义按键与可视化拖动改位，点「保存生效」应用。
- **通用实体手柄适配**：支持蓝牙 / USB-OTG Xbox、PS DualSense/DS4、Switch Pro 及第三方手柄；Windows 被控端自动检测 ViGEmBus 驱动实现原生 Xbox 360 虚拟手柄透传与游戏震动回传，未安装驱动时自动回退免驱键鼠映射。
- **PC 端原生游戏锁定与系统键独占**：
  - 点击顶部 `🎮 游戏` 启用 **Pointer Lock 360° 无限相对视角 + Win32 `ClipCursor` 防划出约束**，隐藏并锁定本机光标防止玩游戏时鼠标划出屏幕；按 **`Ctrl + Alt`** 或 `Alt + Tab` 随时安全释放。
  - Windows 桌面端通过独立线程底层键盘钩子 `WH_KEYBOARD_LL` 独占拦截左/右 **`Win` 键**，焦点在远程窗口时按 `Win` / `Win+D` / `Win+E` / `Win+R` **仅作用于远端电脑**，不会同时呼出两台电脑开始菜单。

### 4. 默认安全与显式权限控制
- **最小默认权限**：默认「允许控制」仅授予**查看画面 + 鼠标 + 键盘**；剪贴板、桌面声音、安全文件传输与管理员/UAC 操作默认关闭，须审批显式勾选并在被控端强制校验。
- **后台原生通知、单次邀请与可信设备绑定**：支持 `litedesk://invite` 与 HTTPS 邀请链接/二维码（不含长期密码）、可信设备独立权限上限、短时内存恢复令牌、受控目录双向文件传输与 UAC 安全桌面控制。

---

## 仓库结构

```text
LiteDesk/
├── crates/
│   ├── protocol/          # 信令 JSON 协议、权限掩码、5 字节鼠标与 16 字节手柄二进制帧、分片文件协议
│   ├── server/            # Linux/Windows 轻量信令服、临时邀请校验、TURN 临时凭证签发
│   ├── host-agent/        # Windows 被控端（DXGI 抓屏、硬编 H.264、WASAPI、ViGEmBus 虚拟手柄、输入防抖、文件传输）
│   └── host-service/      # Windows LocalSystem 服务守护（UAC / 锁屏控制）
├── client/                # Tauri 2.0 桌面客户端（含 Win 键钩子/ClipCursor）+ 共享 React/TS 前端
├── android-litedesk/      # 独立纯远程控制 Android App（PC↔手机双向控制 + 游戏模式 + 实体手柄 + 云端 OTA）
├── android/               # Antigravity Android 伴侣端（官方入口 + LiteDesk 控制 + 游戏模式与手柄 + OTA）
├── deploy/                # Linux 服务端一键安装脚本、coturn 模板、多端云端 OTA 服务 (v3.1.0) 与防火墙模板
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
- **Windows 原生 Xbox 手柄透传（可选）**：在被控电脑安装 [ViGEmBus](https://github.com/nefarius/ViGEmBus) 驱动（未安装时自动使用免驱键鼠映射）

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
- `TCP 8765`（可选）：自托管云端 OTA 更新服务（`deploy/ota_server.py`）

### 3. 打包 Windows 桌面客户端

```powershell
# 干净构建：自动执行类型检查、Rust/Tauri 单元测试、编译 litedesk-host.exe 并生成 NSIS 安装包与溯源清单
.\build-pc-client.ps1 -NoCloudPreset -SkipCloudUpload
```

产物输出在 `dist/`：
- `LiteDesk-v<version>-win-x64-setup.exe`
- `LiteDesk-v<version>-win-x64-portable.exe`
- `build-provenance-v<version>.json`（包含提交哈希、工具链版本、测试状态与 SHA-256）

### 4. 构建独立纯远程控制 Android 客户端（`android-litedesk/`）

```powershell
cd android-litedesk

# 自动从 ../client 构建干净 WebView 资产、运行单元测试并打包 arm64-v8a Release APK
.\build-apk.ps1
```

如需构建**已签名正式版 APK**（切勿将 keystore 或密码提交到仓库），通过环境变量传入签名信息（同样适用于 `android/` 伴侣端）：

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

# 3. Tauri 桌面壳单元测试（托盘/Toast/协议/凭据存储/底层键盘钩子映射）
cargo test --manifest-path client/src-tauri/Cargo.toml --lib

# 4. 独立纯控制 Android App 单元测试（邀请链接/Argon2id/手柄映射）
cd android-litedesk
.\gradlew.bat :app:testDebugUnitTest

# 5. Antigravity 伴侣 Android App 单元测试
cd ..\android
.\gradlew.bat :app:testDebugUnitTest
```

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。安全设计与漏洞反馈请参阅 [SECURITY.md](SECURITY.md)。
