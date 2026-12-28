<#
.SYNOPSIS
    Install, restart, or uninstall LiteDeskService (Windows LocalSystem service)
    so LiteDesk Remote Desktop can control Task Manager, Admin windows, and UAC prompts.
.NOTES
    Uses standard Windows UAC elevation (-Verb RunAs). Requires explicit user approval.
#>
param(
    [switch]$Uninstall,
    [switch]$Restart,
    [switch]$NoPause
)

$ErrorActionPreference = 'Stop'

function Test-IsAdmin {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

if (-not (Test-IsAdmin)) {
    $argList = @(
        '-NoProfile',
        '-ExecutionPolicy', 'Bypass',
        '-File', ('"' + $PSCommandPath + '"')
    )
    if ($Uninstall) { $argList += '-Uninstall' }
    if ($Restart) { $argList += '-Restart' }
    if ($NoPause) { $argList += '-NoPause' }

    Write-Host 'Requesting Windows Administrator approval (UAC) for LiteDeskService...' -ForegroundColor Cyan
    try {
        $proc = Start-Process -FilePath 'powershell.exe' -Verb RunAs -ArgumentList ($argList -join ' ') -Wait -PassThru
        exit $proc.ExitCode
    } catch {
        Write-Host "UAC elevation cancelled or failed: $($_.Exception.Message)" -ForegroundColor Yellow
        exit 1223
    }
}

$ServiceName = 'LiteDeskService'
$ServiceExe = (Join-Path (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path "target\release\litedesk-service.exe")
$HostConfig = Join-Path $PSScriptRoot 'data\litedesk\host.toml'
$LogFile = Join-Path $PSScriptRoot 'data\elevated-service.log'

function Write-StepLog([string]$Msg, [string]$Color = 'White') {
    Write-Host $Msg -ForegroundColor $Color
    try {
        $ts = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
        Add-Content -Path $LogFile -Value "[$ts] $Msg" -Encoding UTF8
    } catch {}
}

try {
    if (-not (Test-Path -LiteralPath $ServiceExe)) {
        throw "未找到 LiteDesk 系统服务程序: $ServiceExe"
    }

    if ($Uninstall) {
        Write-Host '正在停止并卸载 LiteDeskService 管理员系统服务...' -ForegroundColor Yellow
        try {
            & $ServiceExe uninstall
        } catch {
            Write-Host "uninstall 返回警告: $($_.Exception.Message)" -ForegroundColor DarkYellow
        }
        Start-Sleep -Milliseconds 900
        $svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
        if ($svc) {
            try { Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue } catch {}
            & sc.exe delete $ServiceName | Out-Null
            Start-Sleep -Milliseconds 600
        }
        Write-Host '✅ 已卸载 LiteDeskService（将恢复普通权限模式）' -ForegroundColor Green
        if (-not $NoPause) { Start-Sleep -Seconds 2 }
        exit 0
    }

    if ($Restart) {
        Write-Host '正在重启 LiteDeskService 管理员系统服务...' -ForegroundColor Cyan
        $svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
        if (-not $svc) {
            throw 'LiteDeskService 尚未安装，请先点击开启管理员服务。'
        }
        Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 600
        $freshHost = (Join-Path (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path "target-host-bundle\release\litedesk-host.exe")
        $liveHost = (Join-Path (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path "target\release\litedesk-host.exe")
        if ((Test-Path -LiteralPath $freshHost) -and (Test-Path -LiteralPath (Split-Path $liveHost -Parent))) {
            try {
                Copy-Item -LiteralPath $freshHost -Destination $liveHost -Force
                Write-Host '✅ 已同步最新编译的 litedesk-host.exe 核心到系统服务目录' -ForegroundColor Green
            } catch {
                Write-Host "同步 litedesk-host.exe 跳过: $($_.Exception.Message)" -ForegroundColor Yellow
            }
        }
        Start-Service -Name $ServiceName
        Start-Sleep -Seconds 1
        $svc = Get-Service -Name $ServiceName
        Write-Host "✅ LiteDeskService 状态: $($svc.Status)" -ForegroundColor Green
        if (-not $NoPause) { Start-Sleep -Seconds 2 }
        exit 0
    }

    if (-not (Test-Path -LiteralPath $HostConfig)) {
        throw "未找到 LiteDesk 配置文件: $HostConfig（请先在 Mobile Tunnel 中启动一次服务）"
    }

    Write-StepLog '1/3 清理旧的普通权限 litedesk-host 进程与旧服务...' 'Cyan'
    $existingSvc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
    if ($existingSvc) {
        try { & $ServiceExe uninstall | Out-Null } catch {}
        $deadline = (Get-Date).AddSeconds(6)
        while ((Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 300
        }
    }

    Get-Process -Name 'litedesk-host' -ErrorAction SilentlyContinue | ForEach-Object {
        try { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue } catch {}
    }
    Start-Sleep -Milliseconds 500

    $freshHost = (Join-Path (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path "target-host-bundle\release\litedesk-host.exe")
    $liveHost = (Join-Path (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path "target\release\litedesk-host.exe")
    if ((Test-Path -LiteralPath $freshHost) -and (Test-Path -LiteralPath (Split-Path $liveHost -Parent))) {
        try {
            Copy-Item -LiteralPath $freshHost -Destination $liveHost -Force
            Write-StepLog '✅ 已同步最新编译的 litedesk-host.exe 核心到系统服务目录' 'Green'
        } catch {
            Write-StepLog "同步 litedesk-host.exe 跳过: $($_.Exception.Message)" 'Yellow'
        }
    }

    Write-StepLog "2/3 注册并启动 $ServiceName (LocalSystem)..." 'Cyan'
    $instOut = & $ServiceExe install --config $HostConfig 2>&1
    if ($instOut) { Write-StepLog ($instOut -join "`n") 'Gray' }
    if ($LASTEXITCODE -ne 0) {
        throw "litedesk-service.exe install 失败，退出码: $LASTEXITCODE"
    }

    Write-StepLog '3/3 验证系统服务与被控端运行状态...' 'Cyan'
    $deadline = (Get-Date).AddSeconds(8)
    $svcRunning = $false
    $hostRunning = $false
    while ((Get-Date) -lt $deadline) {
        $svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
        $svcRunning = ($svc -and $svc.Status -eq 'Running')
        $hostRunning = [bool](Get-Process -Name 'litedesk-host' -ErrorAction SilentlyContinue)
        if ($svcRunning -and $hostRunning) { break }
        Start-Sleep -Milliseconds 400
    }

    if (-not $svcRunning) {
        throw 'LiteDeskService 未能进入 Running 状态，请检查系统事件日志。'
    }

    Write-Host ''
    Write-Host '============================================================' -ForegroundColor Green
    Write-StepLog '✅ LiteDeskService 管理员系统服务已成功启动！' 'Green'
    Write-Host '   现在手机远程控制可以正常操作任务管理器、管理员窗口和 UAC 提示。' -ForegroundColor Green
    Write-Host '============================================================' -ForegroundColor Green
    if (-not $NoPause) { Start-Sleep -Seconds 2 }
    exit 0
} catch {
    Write-Host ''
    Write-StepLog "❌ 操作失败: $($_.Exception.Message)" 'Red'
    if (-not $NoPause) {
        Write-Host '按任意键关闭窗口...' -ForegroundColor Yellow
        $null = $Host.UI.RawUI.ReadKey('NoEcho,IncludeKeyDown')
    }
    exit 1
}
