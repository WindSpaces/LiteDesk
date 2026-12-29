param(
    [string]$Changelog = '',
    [string]$WebBundleSha256 = '',
    [switch]$SkipFrontendSync,
    [switch]$SkipTests,
    [switch]$AllowUnsignedDev
)

$ErrorActionPreference = 'Stop'

$androidDir = $PSScriptRoot
$repoRoot = Split-Path -Parent (Split-Path -Parent $androidDir)
$webUiDir = Join-Path $repoRoot 'web\remote-ui'
$assetsDst = Join-Path $androidDir 'app\src\main\assets\litedesk'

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
    $ksPath = if ($env:AGY_KEYSTORE_PATH) { $env:AGY_KEYSTORE_PATH }
              elseif ($env:LITEDESK_KEYSTORE_PATH) { $env:LITEDESK_KEYSTORE_PATH }
              else { 'keystore/release.jks' }
    $resolvedKs = if ([System.IO.Path]::IsPathRooted($ksPath)) { $ksPath } else { Join-Path $AppRoot $ksPath }
    $storePwd = if ($env:AGY_STORE_PASSWORD) { $env:AGY_STORE_PASSWORD } else { $env:LITEDESK_STORE_PASSWORD }
    $keyAlias = if ($env:AGY_KEY_ALIAS) { $env:AGY_KEY_ALIAS } else { $env:LITEDESK_KEY_ALIAS }
    $keyPwd = if ($env:AGY_KEY_PASSWORD) { $env:AGY_KEY_PASSWORD } else { $env:LITEDESK_KEY_PASSWORD }

    if ((Test-Path $resolvedKs) -and
        (-not [string]::IsNullOrWhiteSpace($storePwd)) -and
        (-not [string]::IsNullOrWhiteSpace($keyAlias)) -and
        (-not [string]::IsNullOrWhiteSpace($keyPwd))) {
        return $true
    }

    $gp = Join-Path $AppRoot 'gradle.properties'
    if (Test-Path $gp) {
        $text = Get-Content -Path $gp -Raw -Encoding UTF8
        if (($text -match '(AGY|LITEDESK)_STORE_PASSWORD\s*=\s*\S+') -and
            ($text -match '(AGY|LITEDESK)_KEY_ALIAS\s*=\s*\S+') -and
            ($text -match '(AGY|LITEDESK)_KEY_PASSWORD\s*=\s*\S+')) {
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
if (-not $AllowUnsignedDev -and (-not (Test-HasSigningConfig -AppRoot $androidDir))) {
    throw 'REL-01 violation: Release signing credentials (AGY_KEYSTORE_PATH / AGY_STORE_PASSWORD / AGY_KEY_ALIAS / AGY_KEY_PASSWORD) are not configured. Unsigned APKs cannot be built as *-release.apk. Pass -AllowUnsignedDev for a local dev-unsigned APK.'
}

# Optionally rebuild & sync clean frontend WebView assets from ../../web/remote-ui before building APK
if (-not $SkipFrontendSync) {
    if (Test-Path (Join-Path $webUiDir 'package.json')) {
        Write-Host '[Antigravity Companion Build] Building clean shared WebView frontend bundle (web/remote-ui)...' -ForegroundColor Cyan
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

Push-Location $androidDir
try {
    $gradleText = Get-Content -Path 'app\build.gradle.kts' -Raw -Encoding UTF8
    $pkgMatch = [regex]::Match($gradleText, 'applicationId\s*=\s*"([^"]+)"')
    $vcMatch = [regex]::Match($gradleText, 'versionCode\s*=\s*(\d+)')
    $vnMatch = [regex]::Match($gradleText, 'versionName\s*=\s*"([^"]+)"')
    if (-not $vcMatch.Success -or -not $vnMatch.Success) {
        throw 'Could not parse versionCode / versionName from app\build.gradle.kts'
    }
    $packageId = if ($pkgMatch.Success) { $pkgMatch.Groups[1].Value } else { 'com.antigravity.mobile' }
    $versionCode = [int]$vcMatch.Groups[1].Value
    $versionName = $vnMatch.Groups[1].Value

    # Fail-fast clean stale APK outputs before building (BUILD-01 #5)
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
    if (-not $SkipTests) { $tasks += ':app:testDebugUnitTest' }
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
        "LiteDesk-Android-v$versionName-release.apk"
    } else {
        "LiteDesk-Android-v$versionName-dev-unsigned.apk"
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
    $publishedAt = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()

    if ($isSigned) {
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
    }

    $provName = if ($isSigned) { "build-provenance-v$versionName.json" } else { "build-provenance-v$versionName-dev-unsigned.json" }
    $provenanceObj = [ordered]@{
        product           = 'Antigravity Android Companion'
        packageId         = $packageId
        otaChannel        = '/api/app/latest'
        versionName       = $versionName
        versionCode       = $versionCode
        builtAtUtc        = [DateTimeOffset]::UtcNow.ToString('o')
        gitCommit         = $gitCommit
        gitDirty          = $gitDirty
        webBundleSha256   = $WebBundleSha256
        signed            = $isSigned
        signingCertSha256 = $signingCertSha256
        signatureVerifier = $signatureVerifier
        tests             = [ordered]@{
            unitTestsPassed = (-not $SkipTests)
        }
        artifacts         = [ordered]@{
            apk = [ordered]@{
                fileName  = $fileName
                sizeBytes = $sizeBytes
                sha256    = $sha256
            }
        }
    }
    $provenancePath = Join-Path $androidDir "dist\$provName"
    [System.IO.File]::WriteAllText(
        $provenancePath,
        ($provenanceObj | ConvertTo-Json -Depth 6),
        (New-Object System.Text.UTF8Encoding($false))
    )

    Write-Host "`nBuild complete!" -ForegroundColor Green
    Write-Host "  APK        : $destApk ($('{0:N2}' -f ($sizeBytes / 1MB)) MB)"
    Write-Host "  Package ID : $packageId | v$versionName (code $versionCode) | signed=$isSigned" -ForegroundColor Cyan
    if ($signingCertSha256) {
        Write-Host "  Cert SHA256: $signingCertSha256 ($signatureVerifier)" -ForegroundColor Cyan
    }
    Write-Host "  Web Bundle : $WebBundleSha256" -ForegroundColor Cyan
    Write-Host "  Provenance : $provenancePath" -ForegroundColor Cyan
    Write-Host "  SHA-256    : $sha256" -ForegroundColor Cyan
} finally {
    Pop-Location
}
