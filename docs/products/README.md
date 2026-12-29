# LiteDesk 产品矩阵、使用场景与深链接约定

## 1. 产品矩阵与独立发版约定

| 产品 | 目录 | 包名 / 标识 | 正式发布标签格式 | 生产 OTA 通道 |
| :--- | :--- | :--- | :--- | :--- |
| **LiteDesk Desktop** | `apps/desktop` | `com.litedesk.client` | `desktop-v<semver>` | `/api/litedesk-pc/latest` |
| **LiteDesk Android Controller** | `apps/android-controller` | `com.litedesk.mobile` | `android-controller-v<semver>` | `/api/litedesk-mobile/latest` |
| **Antigravity Android Companion** | `apps/android-companion` | `com.antigravity.mobile` | `android-companion-v<semver>` | `/api/app/latest` |
| **Antigravity Bridge** | `services/antigravity-bridge` | Python service | `antigravity-bridge-v<semver>` | — |
| **LiteDesk OTA Server** | `services/ota-server` | Python service | `ota-server-v<semver>` | — |

> 注：早期 `desktop-v3.5.4` / `android-controller-v1.1.3` / `android-companion-v3.5.4` / `antigravity-bridge-v3.0.0` / `ota-server-v3.1.0` 仅作为 Monorepo 迁移阶段历史标记；后续所有正式发布标签均由受控发布流水线在全量校验通过后打标。

## 2. 两个 Android App 的定位与使用场景

### `apps/android-controller`（`com.litedesk.mobile` · 独立纯远程控制端）
- **定位**：轻量、最小权限、专注远程桌面与远程游戏的独立 App（`arm64-v8a` 精简架构）。
- **典型场景**：手机远程控制 Windows 电脑、手机游戏模式 / 实体手柄串流、电脑免 Root 远程控制 Android 手机（`MediaProjection` + `AccessibilityService`）。
- **直接依赖的共享模块**：`:remote-core`、`:invite`、`:webview-bridge`、`:gamepad`、`:updater`。

### `apps/android-companion`（`com.antigravity.mobile` · Antigravity 伴侣端）
- **定位**：面向 Antigravity 桌面用户的移动伴侣端，与 `com.litedesk.mobile` 包名不同，可同机共存安装。
- **典型场景**：快速访问 Antigravity 官方入口、扫描配对二维码接入电脑端桥接服务、便捷发起远程桌面协助。
- **直接依赖的共享模块**：`:remote-core`、`:invite`、`:webview-bridge`、`:gamepad`（不暴露不需要的 `:updater`）。

## 3. 深链接与安全确认行为

| 深链接协议 | 适用产品 | 行为约定 |
| :--- | :--- | :--- |
| `litedesk://invite?v=1&...` | 两个 Android App + Windows 桌面端 | 统一由共享 `com.litedesk.core.invite.InviteLinkParser` 解析校验；**永远先进入显式授权确认弹窗**（展示目标主机、角色、权限范围与剩余有效期），绝不在打开链接时自动建立远控连接。 |
| `https://<host>/invite?v=1&...` / `.../litedesk/invite?...` | 两个 Android App + Windows 桌面端 | 与自定义 Scheme 使用同一校验器，拒绝非 `wss://`/`ws://` 信令协议、过期或版本过新的邀请链接。 |
| `antigravity://pair?url=...&token=...` | 仅 `apps/android-companion` | 仅用于导入电脑端桥接配对凭据（支持按设备签发的独立作用域 Token），不会自动授予远控主机长期密码。 |
