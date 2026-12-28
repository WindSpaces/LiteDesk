# LiteDesk 产品矩阵与独立发版约定

| 产品 | 目录 | 包名 / 标识 | 发布标签格式 | 生产 OTA 通道 |
| :--- | :--- | :--- | :--- | :--- |
| **LiteDesk Desktop** | `apps/desktop` | Windows x64 (`LiteDesk`) | `desktop-v<semver>` | `/api/litedesk-pc/latest` |
| **LiteDesk Android Controller** | `apps/android-controller` | `com.litedesk.mobile` | `android-controller-v<semver>` | `/api/litedesk-mobile/latest` |
| **Antigravity Android Companion** | `apps/android-companion` | `com.antigravity.mobile` | `android-companion-v<semver>` | `/api/app/latest` |
| **Antigravity Bridge** | `services/antigravity-bridge` | Python service | `antigravity-bridge-v<semver>` | — |
| **LiteDesk OTA Server** | `services/ota-server` | Python service | `ota-server-v<semver>` | — |

## 共享边界约定

- **只保留一份的共享代码**：
  - `crates/`：协议、信令、被控端、服务守护
  - `web/remote-ui/`：WebRTC 远控画布、悬浮工具栏、游戏模式、文件传输 UI
  - `android/`：`invite`、`webview-bridge`、`gamepad`、`updater`、`remote-core`
- **各产品独立维护**：
  - 主界面导航、品牌主题、应用图标、`applicationId`、`versionCode`、权限清单与专属功能（如伴侣端官方入口/扫码配对、独立端手机免 Root 被控共享）。
