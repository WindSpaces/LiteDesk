# Antigravity Bridge Service (`services/antigravity-bridge`)

Antigravity 桌面端伴侣桥接服务与本机远程桌面守护脚本（供 `apps/android-companion` 配对与状态同步使用）。

## 目录说明

- `agy_bridge.py`：本地 HTTP + SSE 桥接服务与配对页服务
- `ensure_services.py`：本地 LiteDesk / 桥接服务状态检测与守护脚本
- `pair.html`：扫码配对静态页面
- `test_bridge.py`：桥接鉴权、工作区隔离与远控信息接口单元测试
- `install-elevated-service.ps1` / `start-*.ps1`：Windows 辅助启动与高权限服务安装脚本
- `config.example.json` / `vps-config.example.json`：运行配置示例模板（真实配置存于本机 `data/` 目录，已加入 `.gitignore`）

> [!NOTE]
> 本仓库不提交第三方可执行二进制（如 `cloudflared.exe`、`frpc.exe`）及运行态 `data/` 目录。如需使用公网隧道，请按需从官方 Release 下载对应版本放入 `bin/` 目录或系统 `PATH`。

## 运行单元测试

```powershell
python -m unittest services/antigravity-bridge/test_bridge.py -v
```
