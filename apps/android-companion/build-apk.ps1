param(
    [string]$Changelog = '',
    [switch]$SkipFrontendSync,
    [switch]$SkipTests
)

$ErrorActionPreference = 'Stop'

$androidDir = $PSScriptRoot
$repoRoot = Split-Path -Parent (Split-Path -Parent $androidDir)

# Optionally rebuild & sync clean frontend WebView assets from ../client before building APK
if (-not $SkipFrontendSync) {
    $clientDir = Join-Path $repoRoot 'client'
    if (Test-Path (Join-Path $clientDir 'package.json')) {
        Write-Host '[LiteDesk Android Build] Building clean WebView frontend bundle...' -ForegroundColor Cyan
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
        $assetsDst = Join-Path $androidDir 'app\src\main\assets\litedesk'
        if (Test-Path $assetsDst) { Remove-Item -Path $assetsDst -Recurse -Force }
        New-Item -ItemType Directory -Path $assetsDst -Force | Out-Null
        Copy-Item -Path (Join-Path $clientDir 'dist\*') -Destination $assetsDst -Recurse -Force
    }
}

Set-Location $androidDir

$gradleText = Get-Content -Path 'app\build.gradle.kts' -Raw -Encoding UTF8
$vcMatch = [regex]::Match($gradleText, 'versionCode\s*=\s*(\d+)')
$vnMatch = [regex]::Match($gradleText, 'versionName\s*=\s*"([^"]+)"')
if (-not $vcMatch.Success -or -not $vnMatch.Success) {
    throw 'Could not parse versionCode / versionName from app\build.gradle.kts'
}
$versionCode = [int]$vcMatch.Groups[1].Value
$versionName = $vnMatch.Groups[1].Value
$fileName = "LiteDesk-Android-v$versionName-release.apk"

# Fail-fast clean stale APK outputs before building (BUILD-01 #5)
$rawReleaseApk = 'app\build\outputs\apk\release\app-release.apk'
$rawUnsignedApk = 'app\build\outputs\apk\release\app-release-unsigned.apk'
if (Test-Path $rawReleaseApk) { Remove-Item -Path $rawReleaseApk -Force }
if (Test-Path $rawUnsignedApk) { Remove-Item -Path $rawUnsignedApk -Force }
$destApk = Join-Path 'dist' $fileName
if (Test-Path $destApk) { Remove-Item -Path $destApk -Force }

$gitCommit = 'unknown'
$gitDirty = $false
try {
    $rev = & git rev-parse HEAD 2>$null
    if ($LASTEXITCODE -eq 0 -and $rev) { $gitCommit = $rev.Trim() }
    $st = & git status --porcelain 2>$null
    if ($LASTEXITCODE -eq 0 -and $st) { $gitDirty = ($st.Count -gt 0) }
} catch {}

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
$publishedAt = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()

$manifestObj = [ordered]@{
    versionCode = $versionCode
    versionName = $versionName
    fileName    = $fileName
    sizeBytes   = $sizeBytes
    sha256      = $sha256
    changelog   = $Changelog
    publishedAt = $publishedAt
}
[System.IO.File]::WriteAllText(
    (Join-Path $androidDir 'dist\latest.json'),
    ($manifestObj | ConvertTo-Json -Depth 4),
    (New-Object System.Text.UTF8Encoding($false))
)

$provenanceObj = [ordered]@{
    product     = 'LiteDesk Android Controller'
    versionName = $versionName
    versionCode = $versionCode
    builtAtUtc  = [DateTimeOffset]::UtcNow.ToString('o')
    gitCommit   = $gitCommit
    gitDirty    = $gitDirty
    tests       = [ordered]@{
        unitTestsPassed = (-not $SkipTests)
    }
    artifacts   = [ordered]@{
        apk = [ordered]@{
            fileName  = $fileName
            sizeBytes = $sizeBytes
            sha256    = $sha256
        }
    }
}
$provenancePath = Join-Path $androidDir "dist\build-provenance-v$versionName.json"
[System.IO.File]::WriteAllText(
    $provenancePath,
    ($provenanceObj | ConvertTo-Json -Depth 6),
    (New-Object System.Text.UTF8Encoding($false))
)

Write-Host "`nBuild complete!" -ForegroundColor Green
Write-Host "  APK        : $destApk ($('{0:N2}' -f ($sizeBytes / 1MB)) MB)"
Write-Host "  Version    : v$versionName (code $versionCode)" -ForegroundColor Cyan
Write-Host "  Provenance : $provenancePath" -ForegroundColor Cyan
Write-Host "  SHA-256    : $sha256" -ForegroundColor Cyan
