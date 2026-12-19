<#
.SYNOPSIS
    Builds the Windows NSIS installer, optionally code-signed and with updater artifacts.

.DESCRIPTION
    Runs `pnpm tauri build` in apps/desktop with a temporary config overlay
    (`--config`) that switches on only what the environment provides:

    - Code signing: added only if AMERICANAI_SIGN_THUMBPRINT or
      AMERICANAI_TRUSTED_SIGNING_ENDPOINT is set (see scripts/release-sign.ps1).
      Otherwise the build is unsigned and says so. Nothing is ever fake-signed.
    - Updater artifacts (-UpdaterArtifacts): the installer's minisign
      signature (.sig). Needs TAURI_SIGNING_PRIVATE_KEY (and
      TAURI_SIGNING_PRIVATE_KEY_PASSWORD) in the environment; see
      scripts/release-keygen.ps1.
    - Updater public key / endpoint: AMERICANAI_UPDATER_PUBKEY and
      AMERICANAI_UPDATER_ENDPOINT override plugins.updater in tauri.conf.json
      for this build only.

    Nothing is uploaded or published. The script prints the artifacts it made.

.PARAMETER TargetDir
    Cargo target directory. Default: $env:CARGO_TARGET_DIR, else
    apps/desktop/src-tauri/target.

.PARAMETER WebView2
    offline (default, from tauri.conf.json): the installer embeds the WebView2
    standalone runtime installer, so it works without internet on machines that
    lack WebView2. skip: no WebView2 handling at all; used for the update
    payload, which only ever runs where the app (and so WebView2) already runs.

.PARAMETER UpdaterArtifacts
    Also produce the installer's .sig for the auto-updater.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\release-build.ps1
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\release-build.ps1 -UpdaterArtifacts -WebView2 skip
#>
[CmdletBinding()]
param(
    [string]$TargetDir = $env:CARGO_TARGET_DIR,
    [ValidateSet('offline', 'skip')][string]$WebView2 = 'offline',
    [switch]$UpdaterArtifacts
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$desktop = Join-Path $root 'apps/desktop'

& (Join-Path $PSScriptRoot 'release-version.ps1') -Check
if ($LASTEXITCODE -ne 0) { throw 'Fix the version mismatch first (scripts/release-version.ps1 -Version x.y.z).' }

$overlay = @{ bundle = @{ windows = @{} } }

$signing = 'unsigned'
if ($env:AMERICANAI_SIGN_THUMBPRINT -or $env:AMERICANAI_TRUSTED_SIGNING_ENDPOINT) {
    $signScript = (Resolve-Path (Join-Path $PSScriptRoot 'release-sign.ps1')).Path
    $overlay.bundle.windows.signCommand = @{
        cmd  = 'powershell'
        args = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $signScript, '%1')
    }
    $signing = if ($env:AMERICANAI_SIGN_THUMBPRINT) { 'certificate store (signtool)' } else { 'Azure Trusted Signing' }
}

if ($WebView2 -eq 'skip') {
    # Tauri merges --config into tauri.conf.json (JSON merge patch), so the base
    # file's "silent": true would survive and 'skip' does not accept it: null removes it.
    $overlay.bundle.windows.webviewInstallMode = @{ type = 'skip'; silent = $null }
}

if ($UpdaterArtifacts) {
    if (-not $env:TAURI_SIGNING_PRIVATE_KEY) {
        throw 'Updater artifacts need TAURI_SIGNING_PRIVATE_KEY (see scripts/release-keygen.ps1).'
    }
    $overlay.bundle.createUpdaterArtifacts = $true
}

$updater = @{}
if ($env:AMERICANAI_UPDATER_PUBKEY) { $updater.pubkey = $env:AMERICANAI_UPDATER_PUBKEY.Trim() }
if ($env:AMERICANAI_UPDATER_ENDPOINT) { $updater.endpoints = @($env:AMERICANAI_UPDATER_ENDPOINT.Trim()) }
if ($updater.Count -gt 0) { $overlay.plugins = @{ updater = $updater } }

$overlayPath = Join-Path ([System.IO.Path]::GetTempPath()) ("americanai-build-{0}.json" -f [guid]::NewGuid())
[System.IO.File]::WriteAllText($overlayPath, ($overlay | ConvertTo-Json -Depth 10), (New-Object System.Text.UTF8Encoding $false))

if ($TargetDir) {
    $env:CARGO_TARGET_DIR = $TargetDir
    $out = $TargetDir
} else {
    $out = Join-Path $desktop 'src-tauri/target'
}

Write-Host "Code signing:      $signing"
Write-Host "WebView2 mode:     $WebView2"
Write-Host "Updater artifacts: $([bool]$UpdaterArtifacts)"
Write-Host "Target directory:  $out"

Push-Location $desktop
try {
    & pnpm tauri build --config $overlayPath
    if ($LASTEXITCODE -ne 0) { throw "pnpm tauri build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
    Remove-Item -LiteralPath $overlayPath -ErrorAction SilentlyContinue
}

$bundle = Join-Path $out 'release/bundle/nsis'
Get-ChildItem -LiteralPath $bundle -File | Sort-Object LastWriteTime -Descending | ForEach-Object {
    '{0}  {1:N1} MB' -f $_.FullName, ($_.Length / 1MB)
}
if ($signing -eq 'unsigned') {
    Write-Warning 'The installer is NOT code-signed. Windows SmartScreen will warn on download and first run.'
}
