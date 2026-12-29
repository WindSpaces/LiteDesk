<#
.SYNOPSIS
    Automated negative & positive tests for LiteDesk release guards (REL-01 & tools/verify-release.ps1).
#>
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot

Write-Host '=== 1. PowerShell AST syntax check ===' -ForegroundColor Cyan
$scripts = @(
    'tools\package.ps1',
    'tools\verify-release.ps1',
    'build-pc-client.ps1',
    'start-local-demo.ps1',
    'apps\android-controller\build-apk.ps1',
    'apps\android-companion\build-apk.ps1',
    'services\antigravity-bridge\install-elevated-service.ps1',
    'services\antigravity-bridge\start-remote-desktop.ps1'
)
foreach ($rel in $scripts) {
    $full = Join-Path $repoRoot $rel
    $tokens = $null
    $errs = $null
    [void][System.Management.Automation.Language.Parser]::ParseFile($full, [ref]$tokens, [ref]$errs)
    if ($errs.Count -gt 0) {
        $errs | ForEach-Object { Write-Host $_.Message -ForegroundColor Red }
        throw "Syntax error in $rel"
    }
    Write-Host "  [OK] $rel" -ForegroundColor Green
}

Write-Host '=== 2. REL-01 negative check: unsigned single-app release must fail fast ===' -ForegroundColor Cyan
foreach ($scriptRel in @('apps\android-controller\build-apk.ps1', 'apps\android-companion\build-apk.ps1')) {
    $full = Join-Path $repoRoot $scriptRel
    $cmd = @"
Remove-Item Env:LITEDESK_KEYSTORE_PATH -ErrorAction SilentlyContinue
Remove-Item Env:LITEDESK_STORE_PASSWORD -ErrorAction SilentlyContinue
Remove-Item Env:LITEDESK_KEY_ALIAS -ErrorAction SilentlyContinue
Remove-Item Env:LITEDESK_KEY_PASSWORD -ErrorAction SilentlyContinue
Remove-Item Env:AGY_KEYSTORE_PATH -ErrorAction SilentlyContinue
Remove-Item Env:AGY_STORE_PASSWORD -ErrorAction SilentlyContinue
Remove-Item Env:AGY_KEY_ALIAS -ErrorAction SilentlyContinue
Remove-Item Env:AGY_KEY_PASSWORD -ErrorAction SilentlyContinue
& '$full' -SkipFrontendSync -SkipTests
"@
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $out = powershell.exe -NoProfile -ExecutionPolicy Bypass -Command $cmd 2>&1
        $rc = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prevEap
    }
    if ($rc -eq 0) {
        throw "REL-01 failure: $scriptRel succeeded without release signing credentials!"
    }
    $joined = ($out -join "`n")
    if ($joined -notmatch 'REL-01 violation') {
        throw "REL-01 failure: $scriptRel failed for unexpected reason: $joined"
    }
    Write-Host "  [OK] $scriptRel rejected unsigned release fast." -ForegroundColor Green
}

Write-Host '=== 3. verify-release.ps1 negative check: blocks unsigned/dirty/duplicate-channel ===' -ForegroundColor Cyan
$tmpDir = Join-Path $env:TEMP ('litedesk-guard-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null
try {
    $dummyApk = Join-Path $tmpDir 'app-unsigned.apk'
    [System.IO.File]::WriteAllText($dummyApk, 'not-a-signed-apk')
    $apkHash = (Get-FileHash $dummyApk -Algorithm SHA256).Hash.ToUpperInvariant()
    $apkSize = [int64](Get-Item $dummyApk).Length
    $badManifest = Join-Path $tmpDir 'bad-manifest.json'
    @{
        schemaVersion = 1
        gitCommit     = 'unknown'
        gitDirty      = $true
        testsSkipped  = $true
        webBundle     = @{ sha256 = ('A' * 64) }
        products      = @(
            @{
                target           = 'android-controller'
                platform         = 'android'
                packageId        = 'com.litedesk.mobile'
                versionName      = '1.1.3'
                versionCode      = 5
                otaChannel       = '/api/litedesk-mobile/latest'
                artifactFileName = 'app-unsigned.apk'
                artifactPath     = $dummyApk
                sha256           = $apkHash
                sizeBytes        = $apkSize
                webBundleSha256  = ('B' * 64)
                signed           = $false
                signingCertSha256 = ''
            },
            @{
                target           = 'android-controller'
                platform         = 'android'
                packageId        = 'com.litedesk.mobile'
                versionName      = '1.1.3'
                versionCode      = 5
                otaChannel       = '/api/app/latest'
                artifactFileName = 'dup.apk'
                artifactPath     = $dummyApk
                sha256           = $apkHash
                sizeBytes        = $apkSize
                webBundleSha256  = ('A' * 64)
                signed           = $false
                signingCertSha256 = ''
            }
        )
    } | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 $badManifest

    $verifyScript = Join-Path $repoRoot 'tools\verify-release.ps1'
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $vOut = powershell.exe -NoProfile -ExecutionPolicy Bypass -File $verifyScript -ManifestPath $badManifest 2>&1
        $vRc = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prevEap
    }
    if ($vRc -eq 0) {
        throw 'verify-release.ps1 failed to block invalid manifest!'
    }
    Write-Host '  [OK] verify-release.ps1 blocked invalid manifest with non-zero exit.' -ForegroundColor Green
} finally {
    Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "`nALL RELEASE GUARD TESTS PASSED!" -ForegroundColor Green
exit 0
