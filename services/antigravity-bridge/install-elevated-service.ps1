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
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$ServiceExe = Join-Path $RepoRoot 'target\release\litedesk-service.exe'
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
        throw "LiteDesk service binary not found: $ServiceExe"
    }

    if ($Uninstall) {
        Write-Host 'Stopping and uninstalling LiteDeskService...' -ForegroundColor Yellow
        try {
            & $ServiceExe uninstall
        } catch {
            Write-Host "uninstall warning: $($_.Exception.Message)" -ForegroundColor DarkYellow
        }
        Start-Sleep -Milliseconds 900
        $svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
        if ($svc) {
            try { Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue } catch {}
            & sc.exe delete $ServiceName | Out-Null
            Start-Sleep -Milliseconds 600
        }
        Write-Host '[OK] LiteDeskService uninstalled (standard user mode restored).' -ForegroundColor Green
        if (-not $NoPause) { Start-Sleep -Seconds 2 }
        exit 0
    }

    if ($Restart) {
        Write-Host 'Restarting LiteDeskService...' -ForegroundColor Cyan
        $svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
        if (-not $svc) {
            throw 'LiteDeskService is not installed yet.'
        }
        Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 600
        $freshHost = Join-Path $RepoRoot 'target-host-bundle\release\litedesk-host.exe'
        $liveHost = Join-Path $RepoRoot 'target\release\litedesk-host.exe'
        if ((Test-Path -LiteralPath $freshHost) -and (Test-Path -LiteralPath (Split-Path $liveHost -Parent))) {
            try {
                Copy-Item -LiteralPath $freshHost -Destination $liveHost -Force
                Write-Host '[OK] Synced latest litedesk-host.exe into target\release' -ForegroundColor Green
            } catch {
                Write-Host "Skipped syncing litedesk-host.exe: $($_.Exception.Message)" -ForegroundColor Yellow
            }
        }
        Start-Service -Name $ServiceName
        Start-Sleep -Seconds 1
        $svc = Get-Service -Name $ServiceName
        Write-Host "[OK] LiteDeskService status: $($svc.Status)" -ForegroundColor Green
        if (-not $NoPause) { Start-Sleep -Seconds 2 }
        exit 0
    }

    if (-not (Test-Path -LiteralPath $HostConfig)) {
        throw "LiteDesk host config not found: $HostConfig"
    }

    Write-StepLog '1/3 Stopping previous LiteDeskService and unprivileged litedesk-host processes...' 'Cyan'
    $existingSvc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
    if ($existingSvc) {
        try { & $ServiceExe uninstall | Out-Null } catch {}
        $deadline = (Get-Date).AddSeconds(6)
        while ((Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 300
        }
        if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
            try { Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue } catch {}
            & sc.exe delete $ServiceName | Out-Null
            Start-Sleep -Milliseconds 600
        }
    }

    Get-Process -Name 'litedesk-host' -ErrorAction SilentlyContinue | ForEach-Object {
        try { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue } catch {}
    }
    Start-Sleep -Milliseconds 500

    $freshHost = Join-Path $RepoRoot 'target-host-bundle\release\litedesk-host.exe'
    $liveHost = Join-Path $RepoRoot 'target\release\litedesk-host.exe'
    if ((Test-Path -LiteralPath $freshHost) -and (Test-Path -LiteralPath (Split-Path $liveHost -Parent))) {
        try {
            Copy-Item -LiteralPath $freshHost -Destination $liveHost -Force
            Write-StepLog '[OK] Synced latest litedesk-host.exe into target\release' 'Green'
        } catch {
            Write-StepLog "Skipped syncing litedesk-host.exe: $($_.Exception.Message)" 'Yellow'
        }
    }

    Write-StepLog "2/3 Installing and starting $ServiceName (LocalSystem)..." 'Cyan'
    $instOut = & $ServiceExe install --config $HostConfig 2>&1
    if ($instOut) { Write-StepLog ($instOut -join "`n") 'Gray' }
    if ($LASTEXITCODE -ne 0) {
        throw "litedesk-service.exe install failed with exit code $LASTEXITCODE"
    }

    Write-StepLog '3/3 Verifying LiteDeskService and litedesk-host status...' 'Cyan'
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
        throw 'LiteDeskService failed to enter Running state; check Windows Event Log.'
    }

    Write-Host ''
    Write-Host '============================================================' -ForegroundColor Green
    Write-StepLog '[OK] LiteDeskService (LocalSystem) is now RUNNING!' 'Green'
    Write-Host "     Binary : $ServiceExe" -ForegroundColor Green
    Write-Host "     Config : $HostConfig" -ForegroundColor Green
    Write-Host '============================================================' -ForegroundColor Green
    if (-not $NoPause) { Start-Sleep -Seconds 2 }
    exit 0
} catch {
    Write-Host ''
    Write-StepLog "[ERROR] $($_.Exception.Message)" 'Red'
    if (-not $NoPause) {
        Write-Host 'Press any key to close...' -ForegroundColor Yellow
        $null = $Host.UI.RawUI.ReadKey('NoEcho,IncludeKeyDown')
    }
    exit 1
}
