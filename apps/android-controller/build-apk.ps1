param(
    [string]$Changelog = '',
    [switch]$SkipFrontendSync,
    [switch]$SkipTests
)

$ErrorActionPreference = 'Stop'

$mobileDir = $PSScriptRoot
$repoRoot = Split-Path -Parent (Split-Path -Parent $mobileDir)

# Optionally rebuild & sync clean WebView frontend assets (0 secrets) from ../client
if (-not $SkipFrontendSync) {
    $clientDir = Join-Path $repoRoot 'client'
    if (Test-Path (Join-Path $clientDir 'package.json')) {
        Write-Host '[LiteDeskMobile Build] Building clean WebView frontend assets...' -ForegroundColor Cyan
        Push-Location $clientDir
        try {
            Remove-Item Env:VITE_DEFAULT_SERVER_URL -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_DEVICE_ID -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_SERVER_TOKEN -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_CERT_FINGERPRINT -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_INSECURE_TLS -ErrorAction SilentlyContinue
            Remove-Item Env:VITE_DEFAULT_UPDATE_URL -ErrorAction SilentlyContinue
            & npm.cmd run build
            if ($LASTEXITCODE -ne 0) { throw 'Frontend Vite build failed' }
        } finally {
            Pop-Location
        }
        $assetsDst = Join-Path $mobileDir 'app\src\main\assets\litedesk'
        if (Test-Path $assetsDst) { Remove-Item -Path $assetsDst -Recurse -Force }
        New-Item -ItemType Directory -Path $assetsDst -Force | Out-Null
        Copy-Item -Path (Join-Path $clientDir 'dist\*') -Destination $assetsDst -Recurse -Force
    }
}

Set-Location $mobileDir

$gradleText = Get-Content -Path 'app\build.gradle.kts' -Raw -Encoding UTF8
$vcMatch = [regex]::Match($gradleText, 'versionCode\s*=\s*(\d+)')
$vnMatch = [regex]::Match($gradleText, 'versionName\s*=\s*"([^"]+)"')
if (-not $vcMatch.Success -or -not $vnMatch.Success) {
    throw 'Could not parse versionCode / versionName from app\build.gradle.kts'
}
$versionCode = [int]$vcMatch.Groups[1].Value
$versionName = $vnMatch.Groups[1].Value
$fileName = "LiteDeskMobile-v$versionName-release.apk"

$rawReleaseApk = 'app\build\outputs\apk\release\app-release.apk'
$rawUnsignedApk = 'app\build\outputs\apk\release\app-release-unsigned.apk'
if (Test-Path $rawReleaseApk) { Remove-Item -Path $rawReleaseApk -Force }
if (Test-Path $rawUnsignedApk) { Remove-Item -Path $rawUnsignedApk -Force }
$destApk = Join-Path 'dist' $fileName
if (Test-Path $destApk) { Remove-Item -Path $destApk -Force }

$gradleCmd = if (Test-Path '.\gradlew.bat') { '.\gradlew.bat' } else { 'gradle' }
$tasks = @()
if (-not $SkipTests) { $tasks += ':app:testDebugUnitTest' }
$tasks += ':app:assembleRelease'
$tasks += '--no-daemon'

& $gradleCmd @tasks
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$builtApk = if (Test-Path $rawReleaseApk) { $rawReleaseApk } elseif (Test-Path $rawUnsignedApk) { $rawUnsignedApk } else { '' }
if (-not $builtApk) {
    throw 'Release APK was not generated under app\build\outputs\apk\release\'
}

New-Item -ItemType Directory -Force -Path 'dist' | Out-Null
Copy-Item -Path $builtApk -Destination $destApk -Force

$sha256 = (Get-FileHash -Path $destApk -Algorithm SHA256).Hash.ToUpperInvariant()
$sizeBytes = [int64](Get-Item -Path $destApk).Length

$prov = [ordered]@{
    product     = 'LiteDesk Mobile (Standalone Remote Control + Android Host + Game Mode + OTA)'
    versionName = $versionName
    versionCode = $versionCode
    builtAtUtc  = [DateTimeOffset]::UtcNow.ToString('o')
    fileName    = $fileName
    sizeBytes   = $sizeBytes
    sha256      = $sha256
    changelog   = $Changelog
}
[System.IO.File]::WriteAllText(
    (Join-Path $mobileDir "dist\build-provenance-v$versionName.json"),
    ($prov | ConvertTo-Json -Depth 4),
    (New-Object System.Text.UTF8Encoding($false))
)

Write-Host "`nLiteDeskMobile Release APK built successfully!" -ForegroundColor Green
Write-Host "  APK     : $destApk ($('{0:N2}' -f ($sizeBytes / 1MB)) MB)"
Write-Host "  Version : v$versionName (code $versionCode)" -ForegroundColor Cyan
Write-Host "  SHA-256 : $sha256" -ForegroundColor Cyan
