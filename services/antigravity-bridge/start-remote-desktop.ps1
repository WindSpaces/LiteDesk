param(
    [int]$Port = 9443,
    [string]$DeviceId = "pc-main",
    [string]$RemoteControlDir = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path,
    [switch]$PublicSignaling,
    [switch]$Restart
)

$ErrorActionPreference = 'Stop'

$bridgeDir = $PSScriptRoot
$dataDir = Join-Path $bridgeDir "data"
$liteDeskDir = Join-Path $dataDir "litedesk"
$certsDir = Join-Path $liteDeskDir "certs"
$runtimeJsonPath = Join-Path $dataDir "litedesk-runtime.json"
$credsPath = Join-Path $liteDeskDir "credentials.json"
$serverTomlPath = Join-Path $liteDeskDir "server.toml"
$hostTomlPath = Join-Path $liteDeskDir "host.toml"
$certPath = Join-Path $certsDir "server.crt"
$keyPath = Join-Path $certsDir "server.key"

$serverExe = Join-Path $RemoteControlDir "target\release\litedesk-server.exe"
$hostExe = Join-Path $RemoteControlDir "target\release\litedesk-host.exe"
$cloudflaredExe = Join-Path $bridgeDir "bin\cloudflared.exe"

if (-not (Test-Path $serverExe)) { throw "未找到 litedesk-server.exe: $serverExe" }
if (-not (Test-Path $hostExe)) { throw "未找到 litedesk-host.exe: $hostExe" }

New-Item -ItemType Directory -Force -Path $certsDir | Out-Null

function New-RandomToken([int]$length) {
    $chars = "abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789"
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    $bytes = New-Object byte[] $length
    $rng.GetBytes($bytes)
    $sb = New-Object System.Text.StringBuilder
    foreach ($b in $bytes) {
        [void]$sb.Append($chars[$b % $chars.Length])
    }
    return $sb.ToString()
}

function Get-PrimaryLanIp {
    try {
        $sock = New-Object System.Net.Sockets.Socket(
            [System.Net.Sockets.AddressFamily]::InterNetwork,
            [System.Net.Sockets.SocketType]::Dgram,
            [System.Net.Sockets.ProtocolType]::Udp
        )
        $sock.Connect("8.8.8.8", 80)
        $ip = $sock.LocalEndPoint.Address.IPAddressToString
        $sock.Close()
        if ($ip -and -not $ip.StartsWith("127.")) { return $ip }
    } catch {}
    return "127.0.0.1"
}

function Get-PemCertSha256Fingerprint([string]$pemPath) {
    $pem = Get-Content -Path $pemPath -Raw -Encoding UTF8
    $match = [regex]::Match($pem, "-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----", [System.Text.RegularExpressions.RegexOptions]::Singleline)
    if (-not $match.Success) { throw "无效的 PEM 证书: $pemPath" }
    $b64 = ($match.Groups[1].Value -replace "\s+", "")
    $der = [Convert]::FromBase64String($b64)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $hash = $sha.ComputeHash($der)
    return (($hash | ForEach-Object { $_.ToString("X2") }) -join ":")
}

# Load or generate persistent LiteDesk credentials
if (Test-Path $credsPath) {
    $creds = Get-Content -Path $credsPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $savedDeviceId = if ($creds.deviceId) { $creds.deviceId } else { $DeviceId }
    $savedPassword = if ($creds.password) { $creds.password } else { New-RandomToken 10 }
    $savedServerToken = if ($creds.serverToken) { $creds.serverToken } else { New-RandomToken 24 }
} else {
    $savedDeviceId = $DeviceId
    $savedPassword = New-RandomToken 10
    $savedServerToken = New-RandomToken 24
    $credsObj = [ordered]@{
        deviceId    = $savedDeviceId
        password    = $savedPassword
        serverToken = $savedServerToken
    }
    [System.IO.File]::WriteAllText($credsPath, ($credsObj | ConvertTo-Json -Depth 4), [System.Text.UTF8Encoding]::new($false))
}

$lanIp = Get-PrimaryLanIp

# Write server.toml
$serverToml = @"
listen = "0.0.0.0:$Port"
public_host = "$lanIp"
server_token = "$savedServerToken"
plain_ws = false
cert_path = "certs/server.crt"
key_path = "certs/server.key"
stun_urls = ["stun:stun.miwifi.com:3478", "stun:stun.qq.com:3478"]
"@
[System.IO.File]::WriteAllText($serverTomlPath, $serverToml, [System.Text.UTF8Encoding]::new($false))

if ($Restart) {
    Get-Process -Name "litedesk-host","litedesk-server" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 600
}

$serverLog = Join-Path $liteDeskDir "server.log"
$hostLog = Join-Path $liteDeskDir "host.log"
$tunnelLog = Join-Path $liteDeskDir "signaling-tunnel.log"

$serverProc = $null
$hostProc = $null
$tunnelProc = $null

function Stop-ManagedProcesses {
    foreach ($p in @($script:tunnelProc, $script:hostProc, $script:serverProc)) {
        if ($null -ne $p -and -not $p.HasExited) {
            try { $p.Kill() } catch {}
        }
    }
}

try {
    Write-Host "[LiteDesk] 启动信令服务器 (0.0.0.0:$Port)..." -ForegroundColor Cyan
    $serverErrLog = Join-Path $liteDeskDir "server.err.log"
    $serverProc = Start-Process -FilePath $serverExe `
        -ArgumentList @("--config", $serverTomlPath) `
        -WorkingDirectory $liteDeskDir `
        -NoNewWindow `
        -RedirectStandardOutput $serverLog `
        -RedirectStandardError $serverErrLog `
        -PassThru

    # Wait for TLS certificate generation
    $deadline = (Get-Date).AddSeconds(12)
    while (-not (Test-Path $certPath) -and (Get-Date) -lt $deadline) {
        if ($serverProc.HasExited) {
            throw "litedesk-server 提前退出 (exit=$($serverProc.ExitCode))，请检查 $serverLog / $serverErrLog"
        }
        Start-Sleep -Milliseconds 250
    }
    if (-not (Test-Path $certPath)) {
        throw "等待生成 TLS 证书超时: $certPath"
    }

    $fingerprint = Get-PemCertSha256Fingerprint $certPath
    Write-Host "[LiteDesk] TLS SHA-256 指纹: $fingerprint" -ForegroundColor Green

    Start-Sleep -Milliseconds 500
    Write-Host "[LiteDesk] 启动 Windows 被控端 (DeviceID=$savedDeviceId)..." -ForegroundColor Cyan
    $hostErrLog = Join-Path $liteDeskDir "host.err.log"
    $hostProc = Start-Process -FilePath $hostExe `
        -ArgumentList @(
            "--config", $hostTomlPath,
            "--server", "wss://127.0.0.1:$Port",
            "--server-token", $savedServerToken,
            "--cert-fingerprint", $fingerprint,
            "--device-id", $savedDeviceId,
            "--password", $savedPassword
        ) `
        -WorkingDirectory $liteDeskDir `
        -NoNewWindow `
        -RedirectStandardOutput $hostLog `
        -RedirectStandardError $hostErrLog `
        -PassThru

    $publicWssUrl = ""
    if ($PublicSignaling -and (Test-Path $cloudflaredExe)) {
        Write-Host "[LiteDesk] 正在建立 Cloudflare WSS 公网信令隧道..." -ForegroundColor Cyan
        if (Test-Path $tunnelLog) { Remove-Item $tunnelLog -Force -ErrorAction SilentlyContinue }
        $tunnelErrLog = Join-Path $liteDeskDir "signaling-tunnel.err.log"
        if (Test-Path $tunnelErrLog) { Remove-Item $tunnelErrLog -Force -ErrorAction SilentlyContinue }

        $tunnelProc = Start-Process -FilePath $cloudflaredExe `
            -ArgumentList @(
                "tunnel", "--no-autoupdate", "--protocol", "http2",
                "--url", "https://127.0.0.1:$Port", "--no-tls-verify"
            ) `
            -WorkingDirectory $liteDeskDir `
            -NoNewWindow `
            -RedirectStandardOutput $tunnelLog `
            -RedirectStandardError $tunnelErrLog `
            -PassThru

        $tDeadline = (Get-Date).AddSeconds(20)
        while (-not $publicWssUrl -and (Get-Date) -lt $tDeadline) {
            Start-Sleep -Milliseconds 400
            foreach ($logFile in @($tunnelLog, $tunnelErrLog)) {
                if (Test-Path $logFile) {
                    $content = Get-Content -Path $logFile -Raw -ErrorAction SilentlyContinue
                    if ($content) {
                        $m = [regex]::Match($content, "https://([a-z0-9-]+\.trycloudflare\.com)", [System.Text.RegularExpressions.RegexOptions]::IgnoreCase)
                        if ($m.Success) {
                            $publicWssUrl = "wss://" + $m.Groups[1].Value
                            break
                        }
                    }
                }
            }
        }
        if ($publicWssUrl) {
            Write-Host "[LiteDesk] 公网信令 WSS 已就绪: $publicWssUrl" -ForegroundColor Green
        } else {
            Write-Host "[LiteDesk] 警告：未能在 20s 内获取公网信令地址，将仅使用局域网地址" -ForegroundColor Yellow
        }
    }

    $runtimeObj = [ordered]@{
        serverUrl       = "wss://${lanIp}:${Port}"
        publicServerUrl = $publicWssUrl
        deviceId        = $savedDeviceId
        password        = $savedPassword
        serverToken     = $savedServerToken
        certFingerprint = $fingerprint
        insecureTls     = $false
        updatedAt       = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    }
    [System.IO.File]::WriteAllText($runtimeJsonPath, ($runtimeObj | ConvertTo-Json -Depth 4), [System.Text.UTF8Encoding]::new($false))

    Write-Host "==============================================================" -ForegroundColor DarkCyan
    Write-Host "  LiteDesk 远程控制服务已就绪 (Antigravity Mobile 自动同步)" -ForegroundColor Green
    Write-Host "==============================================================" -ForegroundColor DarkCyan
    Write-Host "  局域网信令 : wss://${lanIp}:${Port}"
    if ($publicWssUrl) {
        Write-Host "  独立公网   : $publicWssUrl"
    } else {
        Write-Host "  公网信令   : 自动复用 agy-bridge 单通道隧道 (wss://<tunnel>/ws/litedesk，零 429 冲突)"
    }
    Write-Host "  设备 ID    : $savedDeviceId"
    Write-Host "  访问密码   : $savedPassword"
    Write-Host "  服务器令牌 : $savedServerToken"
    Write-Host "  TLS 指纹   : $fingerprint"
    Write-Host "  运行配置   : $runtimeJsonPath"
    Write-Host "==============================================================" -ForegroundColor DarkCyan
    Write-Host "  按 Ctrl+C 停止 LiteDesk 服务..."

    # Keep running and monitor children (restarting host if needed)
    while ($true) {
        if ($serverProc.HasExited) {
            Write-Host "[LiteDesk] 信令服务器已退出 (code=$($serverProc.ExitCode))，退出监控。" -ForegroundColor Red
            break
        }
        if ($hostProc.HasExited) {
            Write-Host "[LiteDesk] 被控端意外退出 (code=$($hostProc.ExitCode))，2 秒后自动重启..." -ForegroundColor Yellow
            Start-Sleep -Seconds 2
            $hostProc = Start-Process -FilePath $hostExe `
                -ArgumentList @(
                    "--config", $hostTomlPath,
                    "--server", "wss://127.0.0.1:$Port",
                    "--server-token", $savedServerToken,
                    "--cert-fingerprint", $fingerprint,
                    "--device-id", $savedDeviceId,
                    "--password", $savedPassword
                ) `
                -WorkingDirectory $liteDeskDir `
                -NoNewWindow `
                -RedirectStandardOutput $hostLog `
                -RedirectStandardError $hostErrLog `
                -PassThru
        }
        Start-Sleep -Seconds 2
    }
} finally {
    Stop-ManagedProcesses
}
