<#
.SYNOPSIS
    LiteDesk Monorepo Unified Build & Packaging Script.
.DESCRIPTION
    1. Builds the shared React/TypeScript frontend (web/remote-ui) ONCE and computes a deterministic SHA-256 bundle digest.
    2. Packages selected targets (desktop, android-controller, android-companion) reusing that single Web bundle.
    3. Emits a unified dist/release-manifest.json suitable for tools/verify-release.ps1.
#>
param(
    [ValidateSet("desktop", "android-controller", "android-companion")]
    [string[]]$Targets = @("desktop", "android-controller", "android-companion"),
    [string]$Changelog = "",
    [string]$RuntimeConfigPath = "",
    [string]$UpdateBaseUrl = "",
    [string]$OutputDir = "",
    [switch]$NoCloudPreset,
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"

$toolsDir = $PSScriptRoot
$repoRoot = Split-Path -Parent $toolsDir
$webUiDir = Join-Path $repoRoot "web\remote-ui"
$webDistDir = Join-Path $webUiDir "dist"
$distDir = if ($OutputDir) { $OutputDir } else { Join-Path $repoRoot "dist" }
New-Item -ItemType Directory -Path $distDir -Force | Out-Null

# Prefer Node.js >= 20 LTS if installed in user Programs
$modernNodeDir = Join-Path $env:LOCALAPPDATA "Programs\nodejs"
if (Test-Path (Join-Path $modernNodeDir "node.exe")) {
    $env:PATH = "$modernNodeDir;$env:PATH"
}

function Get-DirectoryDeterministicSha256 {
    param([Parameter(Mandatory = $true)][string]$RootPath)
    $resolvedRoot = (Resolve-Path $RootPath).Path.TrimEnd('\', '/')
    $files = Get-ChildItem -Path $resolvedRoot -Recurse -File | Sort-Object {
        $_.FullName.Substring($resolvedRoot.Length).TrimStart('\', '/').Replace('\', '/')
    }
    $sb = New-Object System.Text.StringBuilder
    $totalBytes = [int64]0
    foreach ($f in $files) {
        $rel = $f.FullName.Substring($resolvedRoot.Length).TrimStart('\', '/').Replace('\', '/')
        $fh = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToUpperInvariant()
        [void]$sb.Append("$rel`:$fh`n")
        $totalBytes += [int64]$f.Length
    }
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($sb.ToString())
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $digest = ([BitConverter]::ToString($sha.ComputeHash($bytes)) -replace '-', '').ToUpperInvariant()
    } finally {
        $sha.Dispose()
    }
    return [ordered]@{
        sha256     = $digest
        fileCount  = $files.Count
        totalBytes = $totalBytes
    }
}

function Find-ApkSigner {
    $cmd = Get-Command apksigner -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $sdkRoots = @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT) | Where-Object { $_ -and (Test-Path $_) }
    foreach ($sdk in $sdkRoots) {
        $btDir = Join-Path $sdk "build-tools"
        if (Test-Path $btDir) {
            $candidate = Get-ChildItem -Path $btDir -Directory | Sort-Object Name -Descending | ForEach-Object {
                $bat = Join-Path $_.FullName "apksigner.bat"
                $bin = Join-Path $_.FullName "apksigner"
                if (Test-Path $bat) { $bat } elseif (Test-Path $bin) { $bin }
            } | Select-Object -First 1
            if ($candidate) { return $candidate }
        }
    }
    return $null
}

function Inspect-ApkSignature {
    param(
        [Parameter(Mandatory = $true)][string]$ApkPath,
        [bool]$SourceWasUnsigned = $false
    )
    $result = [ordered]@{
        signed            = (-not $SourceWasUnsigned)
        signingCertSha256 = ""
        verifier          = "filename-only"
    }
    $apksigner = Find-ApkSigner
    if (-not $apksigner) {
        return $result
    }
    $result.verifier = "apksigner"
    $out = & $apksigner verify --print-certs $ApkPath 2>&1
    if ($LASTEXITCODE -ne 0) {
        $result.signed = $false
        $result.signingCertSha256 = ""
        return $result
    }
    $result.signed = $true
    $joined = ($out -join "`n")
    $m = [regex]::Match($joined, 'Signer #1 certificate SHA-256 digest:\s*([0-9a-fA-F:]+)')
    if ($m.Success) {
        $result.signingCertSha256 = ($m.Groups[1].Value -replace '[^0-9a-fA-F]', '').ToUpperInvariant()
    }
    return $result
}

# Capture git revision & working tree cleanliness
$gitCommit = "unknown"
$gitDirty = $false
Push-Location $repoRoot
try {
    $rev = & git rev-parse HEAD 2>$null
    if ($LASTEXITCODE -eq 0 -and $rev) { $gitCommit = $rev.Trim() }
    $st = & git status --porcelain 2>$null
    if ($LASTEXITCODE -eq 0 -and $st) { $gitDirty = (@($st).Count -gt 0) }
} finally {
    Pop-Location
}

Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host " LiteDesk Unified Package Pipeline" -ForegroundColor Cyan
Write-Host " Targets    : $($Targets -join ', ')"
Write-Host " Git Commit : $gitCommit (dirty=$gitDirty)"
Write-Host " Output Dir : $distDir"
Write-Host "==========================================================" -ForegroundColor Cyan

# Step 1: Build shared web/remote-ui ONCE
$nodeVer = (& node -v).Trim()
if ($nodeVer -match '^v(\d+)\.' -and [int]$Matches[1] -lt 20) {
    throw "Node.js >= 20 LTS is required to build web/remote-ui (found $nodeVer)."
}

$hasAndroidTarget = ($Targets -contains "android-controller") -or ($Targets -contains "android-companion")
if ($RuntimeConfigPath -and (-not $NoCloudPreset) -and $hasAndroidTarget) {
    throw "Refusing to inject desktop RuntimeConfigPath into a shared web/remote-ui bundle when Android targets are also selected. Pass -NoCloudPreset for shared builds, or build -Targets desktop separately."
}

Write-Host "`n[1/2] Building shared web/remote-ui ONCE..." -ForegroundColor Cyan
if (Test-Path $webDistDir) {
    Remove-Item -Path $webDistDir -Recurse -Force
}

Push-Location $webUiDir
try {
    if (-not (Test-Path "node_modules")) {
        & npm.cmd ci
        if ($LASTEXITCODE -ne 0) { throw "npm ci failed in web/remote-ui" }
    }

    # Always sanitize Vite build env unless explicitly building desktop-only with RuntimeConfigPath
    Remove-Item Env:VITE_DEFAULT_SERVER_URL -ErrorAction SilentlyContinue
    Remove-Item Env:VITE_DEFAULT_DEVICE_ID -ErrorAction SilentlyContinue
    Remove-Item Env:VITE_DEFAULT_SERVER_TOKEN -ErrorAction SilentlyContinue
    Remove-Item Env:VITE_DEFAULT_CERT_FINGERPRINT -ErrorAction SilentlyContinue
    Remove-Item Env:VITE_DEFAULT_INSECURE_TLS -ErrorAction SilentlyContinue
    Remove-Item Env:VITE_DEFAULT_UPDATE_URL -ErrorAction SilentlyContinue

    if (-not $NoCloudPreset -and $RuntimeConfigPath -and (Test-Path $RuntimeConfigPath)) {
        $rt = Get-Content $RuntimeConfigPath -Raw | ConvertFrom-Json
        $serverUrl = if ($rt.publicServerUrl) { [string]$rt.publicServerUrl } else { [string]$rt.serverUrl }
        $env:VITE_DEFAULT_SERVER_URL = $serverUrl
        $env:VITE_DEFAULT_DEVICE_ID = [string]$rt.deviceId
        $env:VITE_DEFAULT_SERVER_TOKEN = [string]$rt.serverToken
        $env:VITE_DEFAULT_CERT_FINGERPRINT = [string]$rt.certFingerprint
        $env:VITE_DEFAULT_INSECURE_TLS = if ($rt.insecureTls) { "true" } else { "false" }
        $resolvedUpdateUrl = $UpdateBaseUrl.Trim()
        if (-not $resolvedUpdateUrl -and $serverUrl) {
            try {
                $norm = $serverUrl -replace '^wss://', 'https://' -replace '^ws://', 'http://'
                $uri = [System.Uri]$norm
                if ($uri.Host) { $resolvedUpdateUrl = "http://$($uri.Host):8765" }
            } catch {}
        }
        $env:VITE_DEFAULT_UPDATE_URL = $resolvedUpdateUrl
    }

    if (-not $SkipTests) {
        & npx.cmd tsc --noEmit
        if ($LASTEXITCODE -ne 0) { throw "TypeScript typecheck failed in web/remote-ui" }
    }
    & npm.cmd run build
    if ($LASTEXITCODE -ne 0) { throw "Vite production build failed in web/remote-ui" }
} finally {
    Pop-Location
}

$webBundleInfo = Get-DirectoryDeterministicSha256 -RootPath $webDistDir
Write-Host "  Shared Web Bundle SHA-256 : $($webBundleInfo.sha256) ($($webBundleInfo.fileCount) files, $("{0:N1}" -f ($webBundleInfo.totalBytes / 1KB)) KB)" -ForegroundColor Green

# Step 2: Package each requested product reusing web/remote-ui/dist
Write-Host "`n[2/2] Packaging selected targets..." -ForegroundColor Cyan
$products = @()

foreach ($target in $Targets) {
    switch ($target) {
        "desktop" {
            Write-Host "`n--- Packaging target: desktop (com.litedesk.client) ---" -ForegroundColor Cyan
            $pcArgs = @{
                SkipFrontendBuild = $true
                SkipCloudUpload   = $true
                WebBundleSha256   = $webBundleInfo.sha256
                Changelog         = $Changelog
            }
            if ($NoCloudPreset) { $pcArgs.NoCloudPreset = $true }
            if ($SkipTests) { $pcArgs.SkipTests = $true }
            if ($RuntimeConfigPath) { $pcArgs.RuntimeConfigPath = $RuntimeConfigPath }
            if ($UpdateBaseUrl) { $pcArgs.UpdateBaseUrl = $UpdateBaseUrl }

            Push-Location $repoRoot
            try {
                & (Join-Path $repoRoot "build-pc-client.ps1") @pcArgs
                if ($LASTEXITCODE -ne 0) { throw "Desktop build failed" }
            } finally {
                Pop-Location
            }

            $tauriConf = Get-Content (Join-Path $repoRoot "apps\desktop\tauri.conf.json") -Raw | ConvertFrom-Json
            $ver = [string]$tauriConf.version
            $verCode = 0
            if ($ver -match '^(\d+)\.(\d+)\.(\d+)') {
                $verCode = ([int]$Matches[1] * 10000) + ([int]$Matches[2] * 100) + [int]$Matches[3]
            }
            $fileName = "LiteDesk-v$ver-win-x64-setup.exe"
            $srcFile = Join-Path $repoRoot "dist\$fileName"
            $dstFile = Join-Path $distDir $fileName
            $resolvedDst = Join-Path (Resolve-Path (Split-Path -Parent $dstFile)).Path $fileName
            if ((Resolve-Path $srcFile).Path -ne $resolvedDst) {
                Copy-Item -Path $srcFile -Destination $dstFile -Force
            }
            $sha = (Get-FileHash -Path $dstFile -Algorithm SHA256).Hash.ToUpperInvariant()
            $size = [int64](Get-Item $dstFile).Length

            $products += [ordered]@{
                target            = "desktop"
                productName       = "LiteDesk Desktop"
                platform          = "windows-x64"
                packageId         = [string]$tauriConf.identifier
                versionName       = $ver
                versionCode       = $verCode
                otaChannel        = "/api/litedesk-pc/latest"
                artifactFileName  = $fileName
                artifactPath      = $dstFile
                sha256            = $sha
                sizeBytes         = $size
                webBundleSha256   = $webBundleInfo.sha256
                signed            = $null
                signingCertSha256 = ""
            }
        }

        "android-controller" {
            Write-Host "`n--- Packaging target: android-controller (com.litedesk.mobile) ---" -ForegroundColor Cyan
            $appDir = Join-Path $repoRoot "apps\android-controller"
            $assetsDst = Join-Path $appDir "app\src\main\assets\litedesk"
            New-Item -ItemType Directory -Path $assetsDst -Force | Out-Null
            Get-ChildItem -Path $assetsDst -Force | Where-Object { $_.Name -ne '.gitkeep' } | Remove-Item -Recurse -Force
            Copy-Item -Path (Join-Path $webDistDir "*") -Destination $assetsDst -Recurse -Force

            $apkArgs = @{
                SkipFrontendSync = $true
                WebBundleSha256  = $webBundleInfo.sha256
                Changelog        = $Changelog
            }
            if ($SkipTests) { $apkArgs.SkipTests = $true }
            Push-Location $appDir
            try {
                & (Join-Path $appDir "build-apk.ps1") @apkArgs
                if ($LASTEXITCODE -ne 0) { throw "android-controller build failed" }
            } finally {
                Pop-Location
            }

            $gradleText = Get-Content (Join-Path $appDir "app\build.gradle.kts") -Raw -Encoding UTF8
            $pkgId = [regex]::Match($gradleText, 'applicationId\s*=\s*"([^"]+)"').Groups[1].Value
            $verCode = [int][regex]::Match($gradleText, 'versionCode\s*=\s*(\d+)').Groups[1].Value
            $verName = [regex]::Match($gradleText, 'versionName\s*=\s*"([^"]+)"').Groups[1].Value
            $fileName = "LiteDeskMobile-v$verName-release.apk"
            $srcApk = Join-Path $appDir "dist\$fileName"
            $dstApk = Join-Path $distDir $fileName
            Copy-Item -Path $srcApk -Destination $dstApk -Force

            $wasUnsigned = -not (Test-Path (Join-Path $appDir "app\build\outputs\apk\release\app-release.apk"))
            $sig = Inspect-ApkSignature -ApkPath $dstApk -SourceWasUnsigned $wasUnsigned
            $sha = (Get-FileHash -Path $dstApk -Algorithm SHA256).Hash.ToUpperInvariant()
            $size = [int64](Get-Item $dstApk).Length

            $products += [ordered]@{
                target            = "android-controller"
                productName       = "LiteDesk Android Controller"
                platform          = "android"
                packageId         = $pkgId
                versionName       = $verName
                versionCode       = $verCode
                otaChannel        = "/api/litedesk-mobile/latest"
                artifactFileName  = $fileName
                artifactPath      = $dstApk
                sha256            = $sha
                sizeBytes         = $size
                webBundleSha256   = $webBundleInfo.sha256
                signed            = [bool]$sig.signed
                signingCertSha256 = [string]$sig.signingCertSha256
                signatureVerifier = [string]$sig.verifier
            }
        }

        "android-companion" {
            Write-Host "`n--- Packaging target: android-companion (com.antigravity.mobile) ---" -ForegroundColor Cyan
            $appDir = Join-Path $repoRoot "apps\android-companion"
            $assetsDst = Join-Path $appDir "app\src\main\assets\litedesk"
            New-Item -ItemType Directory -Path $assetsDst -Force | Out-Null
            Get-ChildItem -Path $assetsDst -Force | Where-Object { $_.Name -ne '.gitkeep' } | Remove-Item -Recurse -Force
            Copy-Item -Path (Join-Path $webDistDir "*") -Destination $assetsDst -Recurse -Force

            $apkArgs = @{
                SkipFrontendSync = $true
                WebBundleSha256  = $webBundleInfo.sha256
                Changelog        = $Changelog
            }
            if ($SkipTests) { $apkArgs.SkipTests = $true }
            Push-Location $appDir
            try {
                & (Join-Path $appDir "build-apk.ps1") @apkArgs
                if ($LASTEXITCODE -ne 0) { throw "android-companion build failed" }
            } finally {
                Pop-Location
            }

            $gradleText = Get-Content (Join-Path $appDir "app\build.gradle.kts") -Raw -Encoding UTF8
            $pkgId = [regex]::Match($gradleText, 'applicationId\s*=\s*"([^"]+)"').Groups[1].Value
            $verCode = [int][regex]::Match($gradleText, 'versionCode\s*=\s*(\d+)').Groups[1].Value
            $verName = [regex]::Match($gradleText, 'versionName\s*=\s*"([^"]+)"').Groups[1].Value
            $fileName = "LiteDesk-Android-v$verName-release.apk"
            $srcApk = Join-Path $appDir "dist\$fileName"
            $dstApk = Join-Path $distDir $fileName
            Copy-Item -Path $srcApk -Destination $dstApk -Force

            $wasUnsigned = -not (Test-Path (Join-Path $appDir "app\build\outputs\apk\release\app-release.apk"))
            $sig = Inspect-ApkSignature -ApkPath $dstApk -SourceWasUnsigned $wasUnsigned
            $sha = (Get-FileHash -Path $dstApk -Algorithm SHA256).Hash.ToUpperInvariant()
            $size = [int64](Get-Item $dstApk).Length

            $products += [ordered]@{
                target            = "android-companion"
                productName       = "Antigravity Android Companion"
                platform          = "android"
                packageId         = $pkgId
                versionName       = $verName
                versionCode       = $verCode
                otaChannel        = "/api/app/latest"
                artifactFileName  = $fileName
                artifactPath      = $dstApk
                sha256            = $sha
                sizeBytes         = $size
                webBundleSha256   = $webBundleInfo.sha256
                signed            = [bool]$sig.signed
                signingCertSha256 = [string]$sig.signingCertSha256
                signatureVerifier = [string]$sig.verifier
            }
        }
    }
}

$manifest = [ordered]@{
    schemaVersion = 1
    builtAtUtc    = [DateTimeOffset]::UtcNow.ToString("o")
    gitCommit     = $gitCommit
    gitDirty      = $gitDirty
    testsSkipped  = [bool]$SkipTests
    changelog     = $Changelog.Trim()
    webBundle     = $webBundleInfo
    products      = $products
}

$manifestPath = Join-Path $distDir "release-manifest.json"
[System.IO.File]::WriteAllText(
    $manifestPath,
    ($manifest | ConvertTo-Json -Depth 8),
    (New-Object System.Text.UTF8Encoding($false))
)

Write-Host "`n==========================================================" -ForegroundColor Green
Write-Host " Unified packaging complete!" -ForegroundColor Green
Write-Host " Release Manifest : $manifestPath"
Write-Host " Web Bundle SHA256: $($webBundleInfo.sha256)"
Write-Host " Next Step        : .\tools\verify-release.ps1 -ManifestPath `"$manifestPath`""
Write-Host "==========================================================" -ForegroundColor Green
