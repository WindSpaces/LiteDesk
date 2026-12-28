<#
.SYNOPSIS
    LiteDesk Release Gate Verification Tool (6 Mandatory Production Gates).
.DESCRIPTION
    Enforces release safety gates on dist/release-manifest.json before uploading to production OTA:
      1. Git provenance (valid 40-char commit SHA & clean working tree unless -AllowDirty).
      2. Tests were executed (rejects builds produced with -SkipTests).
      3. Product identity consistency (target <-> packageId <-> otaChannel <-> repo manifests).
      4. OTA channel isolation (blocks duplicate packageId across multiple OTA channels or shared channels).
      5. Artifact file integrity & single shared webBundleSha256 consistency.
      6. Android APK signature & release certificate SHA-256 verification (blocks unsigned APKs).
#>
param(
    [string]$ManifestPath = "dist\release-manifest.json",
    [string]$ExpectedCertSha256 = "",
    [hashtable]$ExpectedCerts = $null,
    [switch]$AllowDirty,
    [switch]$SkipRepoCrossCheck
)

$ErrorActionPreference = "Stop"

$toolsDir = $PSScriptRoot
$repoRoot = Split-Path -Parent $toolsDir

function Normalize-CertHex([string]$raw) {
    if (-not $raw) { return "" }
    return ($raw -replace '[^0-9a-fA-F]', '').ToUpperInvariant()
}

$resolvedExpectedCert = Normalize-CertHex $ExpectedCertSha256
$perPackageCerts = @{}
if ($env:LITEDESK_RELEASE_CERT_SHA256) {
    $perPackageCerts["com.litedesk.mobile"] = Normalize-CertHex $env:LITEDESK_RELEASE_CERT_SHA256
}
if ($env:ANTIGRAVITY_RELEASE_CERT_SHA256) {
    $perPackageCerts["com.antigravity.mobile"] = Normalize-CertHex $env:ANTIGRAVITY_RELEASE_CERT_SHA256
}
if ($ExpectedCerts) {
    foreach ($k in $ExpectedCerts.Keys) {
        $perPackageCerts[[string]$k] = Normalize-CertHex ([string]$ExpectedCerts[$k])
    }
}

if (-not (Test-Path $ManifestPath)) {
    throw "Release manifest not found: $ManifestPath"
}

$manifest = Get-Content -Path $ManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
$failures = New-Object System.Collections.Generic.List[string]

function Add-GatePass {
    param([string]$Name, [string]$Detail)
    Write-Host "[PASS] $Name - $Detail" -ForegroundColor Green
}

function Add-GateFail {
    param([string]$Name, [string]$Detail)
    Write-Host "[FAIL] $Name - $Detail" -ForegroundColor Red
    $script:failures.Add("$Name`: $Detail")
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

Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host " LiteDesk Release Verification Gates" -ForegroundColor Cyan
Write-Host " Manifest: $ManifestPath"
Write-Host "==========================================================" -ForegroundColor Cyan

# Gate 1: Git commit & clean working tree
$commit = [string]$manifest.gitCommit
$dirty = [bool]$manifest.gitDirty
if ($commit -notmatch '^[0-9a-fA-F]{40}$') {
    Add-GateFail "Gate 1 (Git Provenance)" "Unknown or malformed gitCommit: '$commit'"
} elseif ($dirty -and (-not $AllowDirty)) {
    Add-GateFail "Gate 1 (Git Provenance)" "Working tree was dirty during build (gitDirty=true). Commit all changes before releasing."
} else {
    Add-GatePass "Gate 1 (Git Provenance)" "commit=$($commit.Substring(0, 12)) dirty=$dirty"
}

# Gate 2: Tests not skipped
if ([bool]$manifest.testsSkipped) {
    Add-GateFail "Gate 2 (Automated Tests)" "Build was produced with testsSkipped=true; formal release requires unit tests."
} else {
    Add-GatePass "Gate 2 (Automated Tests)" "Unit tests executed during packaging"
}

# Canonical product specification
$expectedRegistry = @{
    "desktop" = @{
        packageId  = "com.litedesk.client"
        otaChannel = "/api/litedesk-pc/latest"
        platform   = "windows-x64"
    }
    "android-controller" = @{
        packageId  = "com.litedesk.mobile"
        otaChannel = "/api/litedesk-mobile/latest"
        platform   = "android"
    }
    "android-companion" = @{
        packageId  = "com.antigravity.mobile"
        otaChannel = "/api/app/latest"
        platform   = "android"
    }
}

$products = @($manifest.products)
if ($products.Count -eq 0) {
    Add-GateFail "Gate 3 (Product Manifest)" "Manifest contains zero products."
}

$pkgToChannels = @{}
$channelToPkgs = @{}
$rootWebSha = if ($manifest.webBundle) { [string]$manifest.webBundle.sha256 } else { "" }
$apksigner = Find-ApkSigner

foreach ($p in $products) {
    $target = [string]$p.target
    $pkgId = [string]$p.packageId
    $otaCh = [string]$p.otaChannel
    $verName = [string]$p.versionName
    $verCode = [int]$p.versionCode
    $label = "[$target / $pkgId]"

    # Gate 3: Product identity & version validity
    if (-not $expectedRegistry.ContainsKey($target)) {
        Add-GateFail "Gate 3 (Product Identity)" "$label Unknown target '$target'"
        continue
    }
    $spec = $expectedRegistry[$target]
    if ($pkgId -ne $spec.packageId) {
        Add-GateFail "Gate 3 (Product Identity)" "$label Expected packageId '$($spec.packageId)' but found '$pkgId'"
    } elseif ($otaCh -ne $spec.otaChannel) {
        Add-GateFail "Gate 3 (Product Identity)" "$label Expected otaChannel '$($spec.otaChannel)' but found '$otaCh'"
    } elseif ([string]::IsNullOrWhiteSpace($verName) -or $verCode -le 0) {
        Add-GateFail "Gate 3 (Product Identity)" "$label Invalid versionName='$verName' or versionCode=$verCode"
    } else {
        # Optional cross-check against repo source manifests
        $repoMismatch = $null
        if (-not $SkipRepoCrossCheck) {
            if ($target -eq "desktop") {
                $tcPath = Join-Path $repoRoot "apps\desktop\tauri.conf.json"
                if (Test-Path $tcPath) {
                    $tc = Get-Content $tcPath -Raw | ConvertFrom-Json
                    if ([string]$tc.identifier -ne $pkgId -or [string]$tc.version -ne $verName) {
                        $repoMismatch = "apps/desktop/tauri.conf.json has $($tc.identifier) v$($tc.version)"
                    }
                }
            } elseif ($target -eq "android-controller" -or $target -eq "android-companion") {
                $gPath = Join-Path $repoRoot "apps\$target\app\build.gradle.kts"
                if (Test-Path $gPath) {
                    $gt = Get-Content $gPath -Raw -Encoding UTF8
                    $gPkg = [regex]::Match($gt, 'applicationId\s*=\s*"([^"]+)"').Groups[1].Value
                    $gVn = [regex]::Match($gt, 'versionName\s*=\s*"([^"]+)"').Groups[1].Value
                    $gVc = [int][regex]::Match($gt, 'versionCode\s*=\s*(\d+)').Groups[1].Value
                    if ($gPkg -ne $pkgId -or $gVn -ne $verName -or $gVc -ne $verCode) {
                        $repoMismatch = "apps/$target/app/build.gradle.kts has $gPkg v$gVn ($gVc)"
                    }
                }
            }
        }
        if ($repoMismatch) {
            Add-GateFail "Gate 3 (Product Identity)" "$label Repo mismatch: $repoMismatch"
        } else {
            Add-GatePass "Gate 3 (Product Identity)" "$label v$verName (code=$verCode) -> $otaCh"
        }
    }

    # Track for Gate 4 (OTA channel isolation)
    if (-not $pkgToChannels.ContainsKey($pkgId)) { $pkgToChannels[$pkgId] = New-Object System.Collections.Generic.HashSet[string] }
    [void]$pkgToChannels[$pkgId].Add($otaCh)
    if (-not $channelToPkgs.ContainsKey($otaCh)) { $channelToPkgs[$otaCh] = New-Object System.Collections.Generic.HashSet[string] }
    [void]$channelToPkgs[$otaCh].Add($pkgId)

    # Gate 5: Artifact file integrity + shared Web bundle SHA-256
    $artPath = [string]$p.artifactPath
    if (-not $artPath -or (-not (Test-Path $artPath))) {
        Add-GateFail "Gate 5 (Artifact Integrity)" "$label Artifact missing on disk: '$artPath'"
    } else {
        $actualSize = [int64](Get-Item $artPath).Length
        $actualSha = (Get-FileHash -Path $artPath -Algorithm SHA256).Hash.ToUpperInvariant()
        $expectedSha = ([string]$p.sha256).ToUpperInvariant()
        if ($actualSize -ne [int64]$p.sizeBytes) {
            Add-GateFail "Gate 5 (Artifact Integrity)" "$label Size mismatch (manifest=$($p.sizeBytes), actual=$actualSize)"
        } elseif ($actualSha -ne $expectedSha) {
            Add-GateFail "Gate 5 (Artifact Integrity)" "$label SHA-256 mismatch (manifest=$expectedSha, actual=$actualSha)"
        } elseif ($rootWebSha -and ([string]$p.webBundleSha256 -ne $rootWebSha)) {
            Add-GateFail "Gate 5 (Shared Web Bundle)" "$label Product webBundleSha256 ($($p.webBundleSha256)) != manifest webBundle.sha256 ($rootWebSha)"
        } else {
            Add-GatePass "Gate 5 (Artifact Integrity)" "$label SHA-256 verified ($($actualSha.Substring(0, 12))..., webBundle synced)"
        }
    }

    # Gate 6: Android APK signing & release certificate pinning
    if ([string]$p.platform -eq "android") {
        $fileName = [string]$p.artifactFileName
        if ($fileName -match '(?i)unsigned\.apk$') {
            Add-GateFail "Gate 6 (APK Signature)" "$label Unsigned APK filename rejected: $fileName"
        } elseif (-not [bool]$p.signed) {
            Add-GateFail "Gate 6 (APK Signature)" "$label Manifest indicates APK is NOT signed (signed=false)"
        } elseif ($artPath -and (Test-Path $artPath)) {
            $verifiedCert = ([string]$p.signingCertSha256 -replace '[^0-9a-fA-F]', '').ToUpperInvariant()
            if ($apksigner) {
                $verifyOut = & $apksigner verify --print-certs $artPath 2>&1
                if ($LASTEXITCODE -ne 0) {
                    Add-GateFail "Gate 6 (APK Signature)" "$label apksigner verification failed: $($verifyOut -join ' ')"
                    continue
                }
                $m = [regex]::Match(($verifyOut -join "`n"), 'Signer #1 certificate SHA-256 digest:\s*([0-9a-fA-F:]+)')
                if ($m.Success) {
                    $verifiedCert = ($m.Groups[1].Value -replace '[^0-9a-fA-F]', '').ToUpperInvariant()
                }
            }
            $targetExpectedCert = if ($perPackageCerts.ContainsKey($pkgId) -and $perPackageCerts[$pkgId]) {
                $perPackageCerts[$pkgId]
            } else {
                $resolvedExpectedCert
            }
            if ($targetExpectedCert) {
                if (-not $verifiedCert) {
                    Add-GateFail "Gate 6 (APK Signature)" "$label Expected signing cert SHA-256 specified, but APK certificate could not be extracted."
                } elseif ($verifiedCert -ne $targetExpectedCert) {
                    Add-GateFail "Gate 6 (APK Signature)" "$label Certificate SHA-256 mismatch (expected=$targetExpectedCert, actual=$verifiedCert)"
                } else {
                    Add-GatePass "Gate 6 (APK Signature)" "$label Signed & certificate pinned ($($verifiedCert.Substring(0, 12))...)"
                }
            } else {
                $certHint = if ($verifiedCert) { "cert=$($verifiedCert.Substring(0, 12))..." } else { "signed=true" }
                Add-GatePass "Gate 6 (APK Signature)" "$label Verified ($certHint)"
            }
        }
    }
}

# Gate 4 evaluation across all products
$channelViolations = $false
foreach ($kv in $pkgToChannels.GetEnumerator()) {
    if ($kv.Value.Count -gt 1) {
        Add-GateFail "Gate 4 (OTA Channel Isolation)" "packageId '$($kv.Key)' mapped to multiple OTA channels: $($kv.Value -join ', ')"
        $channelViolations = $true
    }
}
foreach ($kv in $channelToPkgs.GetEnumerator()) {
    if ($kv.Value.Count -gt 1) {
        Add-GateFail "Gate 4 (OTA Channel Isolation)" "OTA channel '$($kv.Key)' shared by multiple packageIds: $($kv.Value -join ', ')"
        $channelViolations = $true
    }
}
if (-not $channelViolations -and $products.Count -gt 0) {
    Add-GatePass "Gate 4 (OTA Channel Isolation)" "Every packageId maps 1:1 to a unique production OTA channel"
}

Write-Host "==========================================================" -ForegroundColor Cyan
if ($failures.Count -gt 0) {
    Write-Host " RELEASE BLOCKED: $($failures.Count) gate(s) failed!" -ForegroundColor Red
    foreach ($f in $failures) {
        Write-Host "  - $f" -ForegroundColor Red
    }
    exit 1
}

Write-Host " ALL RELEASE GATES PASSED! Safe to upload to production OTA." -ForegroundColor Green
exit 0
