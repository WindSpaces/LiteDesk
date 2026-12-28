# LiteDesk Multi-Product OTA Server (`services/ota-server`)

统一的轻量级多端 OTA 更新与远控配置分发服务（Python 3 标准库，零第三方依赖），默认监听 `8765` 端口。

## 独立产品通道（严格隔离，绝不混发）

| 产品 | 包名 / 标识 | 查询最新接口 | 下载接口 | 发布接口（仅管理员 Token） |
| :--- | :--- | :--- | :--- | :--- |
| **Desktop PC** | `LiteDesk` Windows x64 | `GET /api/litedesk-pc/latest` | `GET /api/litedesk-pc/download` | `POST /api/admin/publish/pc` |
| **Android Controller** | `com.litedesk.mobile` | `GET /api/litedesk-mobile/latest` | `GET /api/litedesk-mobile/download` | `POST /api/admin/publish/litedesk-mobile` |
| **Android Companion** | `com.antigravity.mobile` | `GET /api/app/latest` | `GET /api/app/download` | `POST /api/admin/publish/android` |

## 配置与测试

1. 复制 `config.example.json` 为同目录 `config.json`（已被 `.gitignore` 忽略，切勿提交真实 Token）。
2. 运行单元测试（校验鉴权、发布、文件名与路径穿越防护、SHA-256 校验与通道隔离）：

```powershell
python -m unittest discover -s services/ota-server -p "test_*.py" -v
```
