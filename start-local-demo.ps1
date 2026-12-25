# LiteDesk 本机一键体验脚本：启动本地信令服务端 + Win10 RTX2070 被控端 + Tauri 独立客户端
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$serverExe = Join-Path $root 'target\release\litedesk-server.exe'
$hostExe   = Join-Path $root 'target\release\litedesk-host.exe'
$clientExe = Join-Path $root 'client\src-tauri\target\release\litedesk-client.exe'

foreach ($bin in @($serverExe, $hostExe, $clientExe)) {
    if (!(Test-Path $bin)) {
        throw "未找到可执行文件: $bin，请先编译 release 版本。"
    }
}

$demoDir = Join-Path $root '.local-demo'
New-Item -ItemType Directory -Path $demoDir -Force | Out-Null
$srvCfg  = Join-Path $demoDir 'server.toml'
$hostCfg = Join-Path $demoDir 'host.toml'

if (!(Test-Path $srvCfg)) {
@"
listen = "127.0.0.1:9443"
public_host = "127.0.0.1"
server_token = "local-demo-token"
cert_path = "$($demoDir.Replace('\','/'))/server.crt"
key_path = "$($demoDir.Replace('\','/'))/server.key"
"@ | Set-Content -Encoding UTF8 $srvCfg
}

Write-Host "[1/3] 启动本地 TLS 信令服务端 (wss://127.0.0.1:9443)..." -ForegroundColor Cyan
Start-Process -FilePath $serverExe -ArgumentList "--config `"$srvCfg`"" -WorkingDirectory $demoDir
Start-Sleep -Seconds 1

Write-Host "[2/3] 启动 Win10 被控端 (Device ID: pc-local, 密码: demo1234)..." -ForegroundColor Cyan
Start-Process -FilePath $hostExe -ArgumentList "--config `"$hostCfg`" --server wss://127.0.0.1:9443 --server-token local-demo-token --insecure-tls --device-id pc-local --password demo1234" -WorkingDirectory $demoDir
Start-Sleep -Seconds 1

Write-Host "[3/3] 启动 Tauri 2.0 客户端..." -ForegroundColor Green
Write-Host ""
Write-Host "请在弹出的客户端窗口填入以下信息进行连接（若不想看到递归套娃画面，请将客户端窗口拖到副屏或缩小后测试）：" -ForegroundColor Yellow
Write-Host "  服务器地址 : wss://127.0.0.1:9443"
Write-Host "  设备 ID    : pc-local"
Write-Host "  访问密码   : demo1234"
Write-Host "  服务器Token: local-demo-token （展开「服务器安全配置」填写，并勾选跳过自签校验）"
Start-Process -FilePath $clientExe
