param(
    [string]$Changelog = "",
    [string]$RuntimeConfigPath = "",
    [string]$UpdateBaseUrl = "",
    [string]$WebBundleSha256 = "",
    [switch]$NoCloudPreset,
    [switch]$SkipCloudUpload,
    [switch]$SkipFrontendBuild,
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$webUiDir = Join-Path $repoRoot "web\remote-ui"
$desktopDir = Join-Path $repoRoot "apps\desktop"
$distDir = Join-Path $repoRoot "dist"
$webDistDir = Join-Path $webUiDir "dist"

# BUILD-01 #1: Prefer modern Node.js LTS (Vite 6 requires Node >= 20)
$modernNodeDir = Join-Path $env:LOCALAPPDATA "Programs\nodejs"
if (Test-Path (Join-Path $modernNodeDir "node.exe")) {
    $env:PATH = "$modernNodeDir;$env:PATH"
}

$nodeVer = (& node -v).Trim()
$npmVer = (& npm.cmd -v).Trim()
$rustcVer = (& rustc --version).Trim()
$cargoVer = (& cargo --version).Trim()

if ($nodeVer -match '^v(\d+)\.') {
    $nodeMajor = [int]$Matches[1]
    if ($nodeMajor -lt 20) {
        throw "BUILD-01 violation: Node.js >= 20 LTS is required (found $nodeVer). See .nvmrc."
    }
}

$tauriConf = Get-Content (Join-Path $desktopDir "tauri.conf.json") -Raw | ConvertFrom-Json
$version = [string]$tauriConf.version
$verCode = 0
if ($version -match '^(\d+)\.(\d+)\.(\d+)') {
    $verCode = ([int]$Matches[1] * 10000) + ([int]$Matches[2] * 100) + [int]$Matches[3]
}
Write-Host "[LiteDesk PC Build] Version: v$version (code=$verCode) | Node: $nodeVer | npm: $npmVer | $cargoVer" -ForegroundColor Cyan

# BUILD-01 #5: Fail-fast clean slate — remove stale frontend dist (unless reusing unified build) & previous installer
if (-not $SkipFrontendBuild -and (Test-Path $webDistDir)) {
    Remove-Item -Path $webDistDir -Recurse -Force
}
if ($SkipFrontendBuild -and (-not (Test-Path (Join-Path $webDistDir "index.html")))) {
    throw "-SkipFrontendBuild was specified, but $webDistDir\index.html does not exist."
}
$setupFileName = "LiteDesk-v$version-win-x64-setup.exe"
$setupDst = Join-Path $distDir $setupFileName
$portableDst = Join-Path $distDir "LiteDesk-v$version-win-x64-portable.exe"
if (Test-Path $setupDst) { Remove-Item -Path $setupDst -Force }
if (Test-Path $portableDst) { Remove-Item -Path $portableDst -Force }

# Capture git revision for provenance manifest (BUILD-01 #4)
$gitCommit = "unknown"
$gitDirty = $false
Push-Location $repoRoot
try {
    $rev = & git rev-parse HEAD 2>$null
    if ($LASTEXITCODE -eq 0 -and $rev) { $gitCommit = $rev.Trim() }
    $st = & git status --porcelain 2>$null
    if ($LASTEXITCODE -eq 0 -and $st) { $gitDirty = (@($st).Count -gt 0) }
} catch {} finally {
    Pop-Location
}

# Preflight verification gates (BUILD-01 #2/#3)
$typecheckPassed = $false
$rustTestsPassed = $false
$tauriTestsPassed = $false

if (-not $SkipTests) {
    Write-Host "[LiteDesk PC Build] Preflight 1/3: TypeScript typecheck (web/remote-ui)..." -ForegroundColor Cyan
    Push-Location $webUiDir
    try {
        if (-not (Test-Path "node_modules")) {
            & npm.cmd ci
            if ($LASTEXITCODE -ne 0) { throw "npm ci failed in web/remote-ui" }
        }
        & npx.cmd tsc --noEmit
        if ($LASTEXITCODE -ne 0) { throw "TypeScript typecheck failed" }
        $typecheckPassed = $true
    } finally {
        Pop-Location
    }

    Write-Host "[LiteDesk PC Build] Preflight 2/3: Rust workspace unit tests..." -ForegroundColor Cyan
    Push-Location $repoRoot
    try {
        $env:LITEDESK_SUPPRESS_TOAST = "1"
        & cargo test --locked -p litedesk-protocol -p litedesk-server -p litedesk-host --lib
        if ($LASTEXITCODE -ne 0) { throw "Rust workspace unit tests failed" }
        $rustTestsPassed = $true
    } finally {
        Pop-Location
    }

    Write-Host "[LiteDesk PC Build] Preflight 3/3: Tauri desktop lib unit tests (apps/desktop)..." -ForegroundColor Cyan
    Push-Location $repoRoot
    try {
        & cargo test --locked --manifest-path apps/desktop/Cargo.toml --lib
        if ($LASTEXITCODE -ne 0) { throw "Tauri lib unit tests failed" }
        $tauriTestsPassed = $true
    } finally {
        Pop-Location
    }
}

# Always compile the latest litedesk-host.exe into an isolated target dir (avoids file-lock conflicts
# if LiteDeskService is currently running from target\release\litedesk-host.exe) and stage into Tauri resources.
$hostTargetDir = Join-Path $repoRoot "target-host-bundle"
$hostBin = Join-Path $hostTargetDir "release\litedesk-host.exe"
Write-Host "[LiteDesk PC Build] Building latest litedesk-host.exe..." -ForegroundColor Cyan
Push-Location $repoRoot
try {
    & cargo build --locked --release -p litedesk-host --target-dir $hostTargetDir
    if ($LASTEXITCODE -ne 0) { throw "cargo build litedesk-host failed" }
} finally {
    Pop-Location
}
$resDir = Join-Path $desktopDir "resources"
New-Item -ItemType Directory -Path $resDir -Force | Out-Null
$bundledHostDst = Join-Path $resDir "litedesk-host.exe"
Copy-Item -Path $hostBin -Destination $bundledHostDst -Force
$bundledHostHash = (Get-FileHash -Path $bundledHostDst -Algorithm SHA256).Hash.ToUpper()
$bundledHostSize = [int64](Get-Item $bundledHostDst).Length
Write-Host "[LiteDesk PC Build] Bundled fresh litedesk-host.exe ($("{0:N2}" -f ($bundledHostSize / 1MB)) MB) into apps/desktop/resources." -ForegroundColor Green

# Inject non-password cloud VPS connection + OTA update defaults at build time (only when building frontend here)
$cloudPresetInjected = $false
if (-not $SkipFrontendBuild) {
    if (-not $NoCloudPreset -and $RuntimeConfigPath -and (Test-Path $RuntimeConfigPath)) {
        $rt = Get-Content $RuntimeConfigPath -Raw | ConvertFrom-Json
        $serverUrl = [string]($rt.publicServerUrl)
        if (-not $serverUrl) { $serverUrl = [string]($rt.serverUrl) }
        $env:VITE_DEFAULT_SERVER_URL = $serverUrl
        $env:VITE_DEFAULT_DEVICE_ID = [string]($rt.deviceId)
        $env:VITE_DEFAULT_SERVER_TOKEN = [string]($rt.serverToken)
        $env:VITE_DEFAULT_CERT_FINGERPRINT = [string]($rt.certFingerprint)
        $env:VITE_DEFAULT_INSECURE_TLS = if ($rt.insecureTls) { "true" } else { "false" }

        $resolvedUpdateUrl = $UpdateBaseUrl.Trim()
        if (-not $resolvedUpdateUrl -and $serverUrl) {
            try {
                $norm = $serverUrl -replace '^wss://', 'https://' -replace '^ws://', 'http://'
                $uri = [System.Uri]$norm
                if ($uri.Host) {
                    $resolvedUpdateUrl = "http://$($uri.Host):8765"
                }
            } catch {}
        }
        $env:VITE_DEFAULT_UPDATE_URL = $resolvedUpdateUrl
        $cloudPresetInjected = $true
        Write-Host "[LiteDesk PC Build] Cloud preset loaded: $($env:VITE_DEFAULT_SERVER_URL) | OTA=$($env:VITE_DEFAULT_UPDATE_URL) | device=$($env:VITE_DEFAULT_DEVICE_ID) (password NOT embedded)" -ForegroundColor Green
    } else {
        Remove-Item Env:VITE_DEFAULT_SERVER_URL -ErrorAction SilentlyContinue
        Remove-Item Env:VITE_DEFAULT_DEVICE_ID -ErrorAction SilentlyContinue
        Remove-Item Env:VITE_DEFAULT_SERVER_TOKEN -ErrorAction SilentlyContinue
        Remove-Item Env:VITE_DEFAULT_CERT_FINGERPRINT -ErrorAction SilentlyContinue
        Remove-Item Env:VITE_DEFAULT_INSECURE_TLS -ErrorAction SilentlyContinue
        Remove-Item Env:VITE_DEFAULT_UPDATE_URL -ErrorAction SilentlyContinue
        Write-Host "[LiteDesk PC Build] Building generic client without cloud preset." -ForegroundColor Yellow
    }
}

$nsisDir = Join-Path $desktopDir "target\release\bundle\nsis"
if (Test-Path $nsisDir) {
    Get-ChildItem -Path $nsisDir -Filter "*-setup.exe" | Remove-Item -Force -ErrorAction SilentlyContinue
}

$tauriCli = Join-Path $webUiDir "node_modules\.bin\tauri.cmd"
if (-not (Test-Path $tauriCli)) {
    Push-Location $webUiDir
    try {
        & npm.cmd ci
        if ($LASTEXITCODE -ne 0) { throw "npm ci failed while installing @tauri-apps/cli" }
    } finally {
        Pop-Location
    }
}

$noPrebuildCfg = $null
Push-Location $desktopDir
try {
    $tauriArgs = @("build", "--bundles", "nsis")
    if ($SkipFrontendBuild) {
        $noPrebuildCfg = Join-Path $env:TEMP ("litedesk-tauri-noprebuild-" + [guid]::NewGuid().ToString("N").Substring(0, 8) + ".json")
        [System.IO.File]::WriteAllText($noPrebuildCfg, '{"build":{"beforeBuildCommand":""}}', (New-Object System.Text.UTF8Encoding($false)))
        $tauriArgs += @("--config", $noPrebuildCfg)
    }
    $tauriArgs += @("--", "--locked")
    & $tauriCli @tauriArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Tauri Windows build failed with exit code $LASTEXITCODE"
    }
} finally {
    if ($noPrebuildCfg -and (Test-Path $noPrebuildCfg)) {
        Remove-Item -Path $noPrebuildCfg -Force -ErrorAction SilentlyContinue
    }
    Pop-Location
}

# Compute deterministic webBundleSha256 if not supplied by tools/package.ps1
if (-not $WebBundleSha256 -and (Test-Path $webDistDir)) {
    $resolvedRoot = (Resolve-Path $webDistDir).Path.TrimEnd('\', '/')
    $wFiles = Get-ChildItem -Path $resolvedRoot -Recurse -File | Sort-Object {
        $_.FullName.Substring($resolvedRoot.Length).TrimStart('\', '/').Replace('\', '/')
    }
    $sb = New-Object System.Text.StringBuilder
    foreach ($wf in $wFiles) {
        $rel = $wf.FullName.Substring($resolvedRoot.Length).TrimStart('\', '/').Replace('\', '/')
        $fh = (Get-FileHash -Path $wf.FullName -Algorithm SHA256).Hash.ToUpperInvariant()
        [void]$sb.Append("$rel`:$fh`n")
    }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $WebBundleSha256 = ([BitConverter]::ToString($sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($sb.ToString()))) -replace '-', '').ToUpperInvariant()
    } finally {
        $sha.Dispose()
    }
}

New-Item -ItemType Directory -Path $distDir -Force | Out-Null

$setupSrc = Get-ChildItem -Path $nsisDir -Filter "*-setup.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $setupSrc) {
    throw "NSIS installer not found in $nsisDir"
}

Copy-Item -Path $setupSrc.FullName -Destination $setupDst -Force
$setupInfo = Get-Item $setupDst
$setupHash = (Get-FileHash -Path $setupDst -Algorithm SHA256).Hash.ToUpper()

$portableSrc = Join-Path $desktopDir "target\release\litedesk-client.exe"
$portableHash = ""
$portableSize = [int64]0
if (Test-Path $portableSrc) {
    Copy-Item -Path $portableSrc -Destination $portableDst -Force
    $portableSize = [int64](Get-Item $portableDst).Length
    $portableHash = (Get-FileHash -Path $portableDst -Algorithm SHA256).Hash.ToUpper()
}

$publishedAt = [int64][DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$manifestObj = [ordered]@{
    versionCode = $verCode
    versionName = $version
    fileName    = $setupFileName
    sizeBytes   = [int64]$setupInfo.Length
    sha256      = $setupHash
    changelog   = $Changelog.Trim()
    publishedAt = $publishedAt
}
$manifestPath = Join-Path $distDir "latest.json"
$manifestJson = $manifestObj | ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText($manifestPath, $manifestJson, (New-Object System.Text.UTF8Encoding($false)))

# BUILD-01 #4: Release provenance manifest (commit, toolchains, tests, shared web bundle & artifact SHA-256)
$provenanceObj = [ordered]@{
    product             = "LiteDesk Windows Client"
    packageId           = [string]$tauriConf.identifier
    otaChannel          = "/api/litedesk-pc/latest"
    versionName         = $version
    versionCode         = $verCode
    builtAtUtc          = [DateTimeOffset]::UtcNow.ToString("o")
    gitCommit           = $gitCommit
    gitDirty            = $gitDirty
    webBundleSha256     = $WebBundleSha256
    cloudPresetInjected = $cloudPresetInjected
    passwordEmbedded    = $false
    toolchain           = [ordered]@{
        node  = $nodeVer
        npm   = $npmVer
        rustc = $rustcVer
        cargo = $cargoVer
        os    = [System.Environment]::OSVersion.VersionString
    }
    tests               = [ordered]@{
        skipped                  = [bool]$SkipTests
        typecheckPassed          = $typecheckPassed
        rustWorkspaceTestsPassed = $rustTestsPassed
        tauriLibTestsPassed      = $tauriTestsPassed
    }
    artifacts           = [ordered]@{
        installer        = [ordered]@{
            fileName  = $setupFileName
            sizeBytes = [int64]$setupInfo.Length
            sha256    = $setupHash
        }
        portable         = [ordered]@{
            fileName  = "LiteDesk-v$version-win-x64-portable.exe"
            sizeBytes = $portableSize
            sha256    = $portableHash
        }
        bundledHostAgent = [ordered]@{
            fileName  = "litedesk-host.exe"
            sizeBytes = $bundledHostSize
            sha256    = $bundledHostHash
        }
    }
}
$provenancePath = Join-Path $distDir "build-provenance-v$version.json"
[System.IO.File]::WriteAllText(
    $provenancePath,
    ($provenanceObj | ConvertTo-Json -Depth 6),
    (New-Object System.Text.UTF8Encoding($false))
)

Write-Host ""
Write-Host "Build completed successfully!" -ForegroundColor Green
Write-Host "  Installer  : $setupDst ($("{0:N2}" -f ($setupInfo.Length / 1MB)) MB)"
Write-Host "  Manifest   : $manifestPath"
Write-Host "  Provenance : $provenancePath"
Write-Host "  SHA-256    : $setupHash"
if ($WebBundleSha256) {
    Write-Host "  Web Bundle : $WebBundleSha256"
}
if (Test-Path $portableDst) {
    Write-Host "  Portable   : $portableDst ($("{0:N2}" -f ($portableSize / 1MB)) MB)"
}

# Auto-publish directly to 24/7 Cloud VPS OTA service (optional, requires explicit local RuntimeConfigPath)
if (-not $SkipCloudUpload -and $RuntimeConfigPath -and (Test-Path $RuntimeConfigPath)) {
    $bridgeDataDir = Split-Path -Parent $RuntimeConfigPath
    $cfgPath = Join-Path $bridgeDataDir "config.json"
    $vpsPath = Join-Path $bridgeDataDir "vps-config.json"
    if ((Test-Path $cfgPath) -and (Test-Path $vpsPath)) {
        $cfg = Get-Content $cfgPath -Raw | ConvertFrom-Json
        $vps = Get-Content $vpsPath -Raw | ConvertFrom-Json
        if ($vps.enabled -and $vps.host -and $cfg.token) {
            $otaPort = if ($vps.bridgePublicPort) { [int]$vps.bridgePublicPort } else { 8765 }
            $uploadUrl = "http://$($vps.host):$otaPort/api/admin/publish/pc"
            Write-Host "`nUploading v$version to Cloud VPS OTA ($uploadUrl)..." -ForegroundColor Cyan
            $changelogB64 = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($Changelog.Trim()))
            $headers = @{
                'Authorization'   = "Bearer $($cfg.token)"
                'X-File-Name'     = $setupFileName
                'X-Version-Name'  = $version
                'X-Version-Code'  = "$verCode"
                'X-File-SHA256'   = $setupHash
                'X-Changelog-B64' = $changelogB64
            }
            $resp = Invoke-RestMethod -Uri $uploadUrl -Method Post -InFile $setupDst -ContentType 'application/octet-stream' -Headers $headers -TimeoutSec 90
            if ($resp.ok) {
                Write-Host "Cloud VPS OTA published! Windows LiteDesk clients can now update to v$version immediately." -ForegroundColor Green
            } else {
                Write-Warning "Cloud VPS upload returned unexpected response: $($resp | ConvertTo-Json -Compress)"
            }
        }
    }
}
