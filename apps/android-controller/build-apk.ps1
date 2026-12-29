param(
    [string]$Changelog = '',
    [string]$WebBundleSha256 = '',
    [switch]$SkipFrontendSync,
    [switch]$SkipTests,
    [switch]$AllowUnsignedDev
)

$ErrorActionPreference = 'Stop'

$mobileDir = $PSScriptRoot
$repoRoot = Split-Path -Parent (Split-Path -Parent $mobileDir)
$webUiDir = Join-Path $repoRoot 'web\remote-ui'
$assetsDst = Join-Path $mobileDir 'app\src\main\assets\litedesk'

function Find-ApkSigner {
    $cmd = Get-Command apksigner -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $sdkRoots = @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT) | Where-Object { $_ -and (Test-Path $_) }
    foreach ($sdk in $sdkRoots) {
        $btDir = Join-Path $sdk 'build-tools'
        if (Test-Path $btDir) {
            $candidate = Get-ChildItem -Path $btDir -Directory | Sort-Object Name -Descending | ForEach-Object {
                $bat = Join-Path $_.FullName 'apksigner.bat'
                $bin = Join-Path $_.FullName 'apksigner'
                if (Test-Path $bat) { $bat } elseif (Test-Path $bin) { $bin }
            } | Select-Object -First 1
            if ($candidate) { return $candidate }
        }
    }
    return $null
}

function Verify-SignedApk {
    param([Parameter(Mandatory = $true)][string]$ApkPath)
    $apksigner = Find-ApkSigner
    if (-not $apksigner) {
        return [ordered]@{
            verified          = $true
            signingCertSha256 = ''
            verifier          = 'gradle-signing-only'
        }
    }
    $out = & $apksigner verify --print-certs $ApkPath 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "REL-01 violation: apksigner verification failed for $ApkPath : $($out -join ' ')"
    }
    $certSha = ''
    $m = [regex]::Match(($out -join "`n"), 'Signer #1 certificate SHA-256 digest:\s*([0-9a-fA-F:]+)')
    if ($m.Success) {
        $certSha = ($m.Groups[1].Value -replace '[^0-9a-fA-F]', '').ToUpperInvariant()
    }
    return [ordered]@{
        verified          = $true
        signingCertSha256 = $certSha
        verifier          = 'apksigner'
    }
}

function Test-HasSigningConfig {
    param([string]$AppRoot)
    $ksPath = $env:LITEDESK_KEYSTORE_PATH
    if (-not $ksPath) { $ksPath = 'keystore/litedesk-release.jks' }
    $resolvedKs = if ([System.IO.Path]::IsPathRooted($ksPath)) { $ksPath } else { Join-Path $AppRoot $ksPath }
    $hasEnv = (Test-Path $resolvedKs) -and
        (-not [string]::IsNullOrWhiteSpace($env:LITEDESK_STORE_PASSWORD)) -and
        (-not [string]::IsNullOrWhiteSpace($env:LITEDESK_KEY_ALIAS)) -and
        (-not [string]::IsNullOrWhiteSpace($env:LITEDESK_KEY_PASSWORD))
    if ($hasEnv) { return $true }

    $gp = Join-Path $AppRoot 'gradle.properties'
    if (Test-Path $gp) {
        $text = Get-Content -Path $gp -Raw -Encoding UTF8
        if ($text -match 'LITEDESK_STORE_PASSWORD\s*=\s*\S+' -and
            $text -match 'LITEDESK_KEY_ALIAS\s*=\s*\S+' -and
            $text -match 'LITEDESK_KEY_PASSWORD\s*=\s*\S+') {
            return $true
        }
    }
    return $false
}

function Get-AssetsBundleSha256 {
    param([string]$RootPath)
    if (-not (Test-Path $RootPath)) { return '' }
    $resolvedRoot = (Resolve-Path $RootPath).Path.TrimEnd('\', '/')
    $files = Get-ChildItem -Path $resolvedRoot -Recurse -File | Where-Object { $_.Name -ne '.gitkeep' } | Sort-Object {
        $_.FullName.Substring($resolvedRoot.Length).TrimStart('\', '/').Replace('\', '/')
    }
    if ($files.Count -eq 0) { return '' }
    $sb = New-Object System.Text.StringBuilder
    foreach ($f in $files) {
        $rel = $f.FullName.Substring($resolvedRoot.Length).TrimStart('\', '/').Replace('\', '/')
        $fh = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToUpperInvariant()
        [void]$sb.Append("$rel`:$fh`n")
    }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        return ([BitConverter]::ToString($sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($sb.ToString()))) -replace '-', '').ToUpperInvariant()
    } finally {
        $sha.Dispose()
    }
}

# REL-01: Fail fast if release signing is missing and -AllowUnsignedDev was not explicitly passed
if (-not $AllowUnsignedDev -and (-not (Test-HasSigningConfig -AppRoot $mobileDir))) {
    throw 'REL-01 violation: Release signing credentials (LITEDESK_KEYSTORE_PATH / LITEDESK_STORE_PASSWORD / LITEDESK_KEY_ALIAS / LITEDESK_KEY_PASSWORD) are not configured. Unsigned APKs cannot be built as *-release.apk. Pass -AllowUnsignedDev for a local dev-unsigned APK.'
}

# Optionally rebuild & sync clean WebView frontend assets (0 secrets) from ../../web/remote-ui
if (-not $SkipFrontendSync) {
    if (Test-Path (Join-Path $webUiDir 'package.json')) {
        Write-Host '[LiteDeskMobile Build] Building clean shared WebView frontend assets (web/remote-ui)...' -ForegroundColor Cyan
        Push-Location $webUiDir
        try {
            Remove-Item Env:VITE_DEFAULT_SERVER_URL -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_DEVICE_ID -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_SERVER_TOKEN -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_CERT_FINGERPRINT -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_INSECURE_TLS -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_UPDATE_URL -ErrorAction SilentlyContinue
            if (-not (Test-Path 'node_modules')) {
                & npm.cmd ci
                if ($LASTEXITCODE -ne 0) { throw 'npm ci failed in web/remote-ui' }
            }
            & npm.cmd run build
            if ($LASTEXITCODE -ne 0) { throw 'Frontend Vite build failed' }
        } finally {
            Pop-Location
        }
        New-Item -ItemType Directory -Path $assetsDst -Force | Out-Null
        Get-ChildItem -Path $assetsDst -Force | Where-Object { $_.Name -ne '.gitkeep' } | Remove-Item -Recurse -Force
        Copy-Item -Path (Join-Path $webUiDir 'dist\*') -Destination $assetsDst -Recurse -Force
    }
}

if (-not $WebBundleSha256) {
    $WebBundleSha256 = Get-AssetsBundleSha256 -RootPath $assetsDst
}

Push-Location $mobileDir
try {
    $gradleText = Get-Content -Path 'app\build.gradle.kts' -Raw -Encoding UTF8
    $pkgMatch = [regex]::Match($gradleText, 'applicationId\s*=\s*"([^"]+)"')
    $vcMatch = [regex]::Match($gradleText, 'versionCode\s*=\s*(\d+)')
    $vnMatch = [regex]::Match($gradleText, 'versionName\s*=\s*"([^"]+)"')
    if (-not $vcMatch.Success -or -not $vnMatch.Success) {
        throw 'Could not parse versionCode / versionName from app\build.gradle.kts'
    }
    $packageId = if ($pkgMatch.Success) { $pkgMatch.Groups[1].Value } else { 'com.litedesk.mobile' }
    $versionCode = [int]$vcMatch.Groups[1].Value
    $versionName = $vnMatch.Groups[1].Value

    $rawReleaseApk = 'app\build\outputs\apk\release\app-release.apk'
    $rawUnsignedApk = 'app\build\outputs\apk\release\app-release-unsigned.apk'
    if (Test-Path $rawReleaseApk) { Remove-Item -Path $rawReleaseApk -Force }
    if (Test-Path $rawUnsignedApk) { Remove-Item -Path $rawUnsignedApk -Force }

    $gitCommit = 'unknown'
    $gitDirty = $false
    try {
        $rev = & git rev-parse HEAD 2>$null
        if ($LASTEXITCODE -eq 0 -and $rev) { $gitCommit = $rev.Trim() }
        $st = & git status --porcelain 2>$null
        if ($LASTEXITCODE -eq 0 -and $st) { $gitDirty = (@($st).Count -gt 0) }
    } catch {}

    $gradleCmd = if (Test-Path '.\gradlew.bat') { '.\gradlew.bat' } else { 'gradle' }
    $tasks = @()
    if (-not $SkipTests) {
        $tasks += ':updater:testDebugUnitTest'
        $tasks += ':app:testDebugUnitTest'
    }
    $tasks += ':app:assembleRelease'
    $tasks += '--no-daemon'

    & $gradleCmd @tasks
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $hasSignedApk = Test-Path $rawReleaseApk
    $hasUnsignedApk = Test-Path $rawUnsignedApk

    if (-not $hasSignedApk) {
        if (-not $AllowUnsignedDev) {
            throw 'REL-01 violation: Signed app-release.apk was NOT generated (only unsigned output found). Refusing to produce *-release.apk.'
        }
        if (-not $hasUnsignedApk) {
            throw 'Unsigned APK was not generated under app\build\outputs\apk\release\'
        }
    }

    $isSigned = $hasSignedApk
    $builtApk = if ($isSigned) { $rawReleaseApk } else { $rawUnsignedApk }
    $fileName = if ($isSigned) {
        "LiteDeskMobile-v$versionName-release.apk"
    } else {
        "LiteDeskMobile-v$versionName-dev-unsigned.apk"
    }

    New-Item -ItemType Directory -Force -Path 'dist' | Out-Null
    $destApk = Join-Path 'dist' $fileName
    if (Test-Path $destApk) { Remove-Item -Path $destApk -Force }
    Copy-Item -Path $builtApk -Destination $destApk -Force

    $signingCertSha256 = ''
    $signatureVerifier = 'none'
    if ($isSigned) {
        $sigInfo = Verify-SignedApk -ApkPath $destApk
        $signingCertSha256 = $sigInfo.signingCertSha256
        $signatureVerifier = $sigInfo.verifier
    }

    $sha256 = (Get-FileHash -Path $destApk -Algorithm SHA256).Hash.ToUpperInvariant()
    $sizeBytes = [int64](Get-Item -Path $destApk).Length

    $provName = if ($isSigned) { "build-provenance-v$versionName.json" } else { "build-provenance-v$versionName-dev-unsigned.json" }
    $prov = [ordered]@{
        product           = 'LiteDesk Android Controller (Standalone Remote Control + Android Host + Game Mode + OTA)'
        packageId         = $packageId
        otaChannel        = '/api/litedesk-mobile/latest'
        versionName       = $versionName
        versionCode       = $versionCode
        builtAtUtc        = [DateTimeOffset]::UtcNow.ToString('o')
        gitCommit         = $gitCommit
        gitDirty          = $gitDirty
        webBundleSha256   = $WebBundleSha256
        signed            = $isSigned
        signingCertSha256 = $signingCertSha256
        signatureVerifier = $signatureVerifier
        fileName          = $fileName
        sizeBytes         = $sizeBytes
        sha256            = $sha256
        changelog         = $Changelog
    }
    [System.IO.File]::WriteAllText(
        (Join-Path $mobileDir "dist\$provName"),
        ($prov | ConvertTo-Json -Depth 4),
        (New-Object System.Text.UTF8Encoding($false))
    )

    Write-Host "`nLiteDeskMobile APK built successfully!" -ForegroundColor Green
    Write-Host "  APK        : $destApk ($('{0:N2}' -f ($sizeBytes / 1MB)) MB)"
    Write-Host "  Package ID : $packageId | v$versionName (code $versionCode) | signed=$isSigned" -ForegroundColor Cyan
    if ($signingCertSha256) {
        Write-Host "  Cert SHA256: $signingCertSha256 ($signatureVerifier)" -ForegroundColor Cyan
    }
    Write-Host "  Web Bundle : $WebBundleSha256" -ForegroundColor Cyan
    Write-Host "  SHA-256    : $sha256" -ForegroundColor Cyan
} finally {
    Pop-Location
}
