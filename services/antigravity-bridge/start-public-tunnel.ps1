param(
    [int]$Port = 8765,
    [string]$TunnelToken = "",
    [switch]$NoBrowser
)

$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

Write-Host "Starting Antigravity Mobile Bridge with Cloudflare Public HTTPS Tunnel..." -ForegroundColor Cyan

if (-not $NoBrowser) {
    Start-Job -ScriptBlock {
        param($p)
        Start-Sleep -Seconds 6
        Start-Process "http://127.0.0.1:$p/pair"
    } -ArgumentList $Port | Out-Null
}

if ($TunnelToken) {
    python "$PSScriptRoot\agy_bridge.py" --port $Port --tunnel-token $TunnelToken
} else {
    python "$PSScriptRoot\agy_bridge.py" --port $Port --public
}
