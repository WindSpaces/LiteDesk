param(
    [int]$Port = 8765,
    [switch]$NoBrowser
)

$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

Write-Host "Starting Antigravity Mobile Bridge on port $Port..." -ForegroundColor Cyan

# Check firewall rule hint (non-blocking)
$fwRule = Get-NetFirewallRule -DisplayName "Antigravity Mobile Bridge*" -ErrorAction SilentlyContinue
if (-not $fwRule) {
    Write-Host "[提示] 若手机同一 Wi-Fi 下无法连接电脑，可以管理员身份运行以下命令放行 8765 端口：" -ForegroundColor Yellow
    Write-Host "  New-NetFirewallRule -DisplayName 'Antigravity Mobile Bridge' -Direction Inbound -Protocol TCP -LocalPort $Port -Action Allow" -ForegroundColor DarkYellow
}

if (-not $NoBrowser) {
    Start-Job -ScriptBlock {
        param($p)
        Start-Sleep -Seconds 2
        Start-Process "http://127.0.0.1:$p/pair"
    } -ArgumentList $Port | Out-Null
}

python "$PSScriptRoot\agy_bridge.py" --port $Port
