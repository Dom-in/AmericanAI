<#
.SYNOPSIS
    Sets or checks the release version in every place it is written.

.DESCRIPTION
    apps/desktop/package.json is the source: tauri.conf.json reads its
    version from there ("version": "../package.json"), so the installer, the
    updater and the app's About panel all follow it. Two Cargo manifests also
    carry a version and must agree, because the Rust side reports
    CARGO_PKG_VERSION in logs and Settings:

        apps/desktop/package.json            "version"
        apps/desktop/src-tauri/Cargo.toml    [package] version
        Cargo.toml (root)                    [workspace.package] version

    Cargo.lock files are updated by the next cargo build; this script does not
    touch them.

.PARAMETER Version
    The new version, semver without a leading "v" (e.g. 0.2.0). Omit with -Check.

.PARAMETER Check
    Do not write anything; exit 1 if the three versions differ, or if -Version
    is given and they differ from it (the release workflow passes the tag).

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\release-version.ps1 -Version 0.2.0
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\release-version.ps1 -Check
#>
[CmdletBinding()]
param(
    [string]$Version,
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$packageJson = Join-Path $root 'apps/desktop/package.json'
$desktopToml = Join-Path $root 'apps/desktop/src-tauri/Cargo.toml'
$rootToml = Join-Path $root 'Cargo.toml'

if ($Version) {
    $Version = $Version.TrimStart('v')
    if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
        throw "Version '$Version' is not semver (MAJOR.MINOR.PATCH[-pre])."
    }
}
if (-not $Check -and -not $Version) { throw 'Pass -Version x.y.z, or -Check.' }

# The first `version = "..."` after a section header.
$sectionVersion = '(?ms)(^\[{0}\][^\[]*?^version\s*=\s*")([^"]+)(")'

function Read-Versions {
    $pkg = (Get-Content -Raw $packageJson | ConvertFrom-Json).version
    $desk = [regex]::Match((Get-Content -Raw $desktopToml), ($sectionVersion -f 'package')).Groups[2].Value
    $ws = [regex]::Match((Get-Content -Raw $rootToml), ($sectionVersion -f 'workspace\.package')).Groups[2].Value
    [ordered]@{
        'apps/desktop/package.json'         = $pkg
        'apps/desktop/src-tauri/Cargo.toml' = $desk
        'Cargo.toml [workspace.package]'    = $ws
    }
}

function Set-Utf8NoBom([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding $false))
}

if ($Check) {
    $v = Read-Versions
    $v.GetEnumerator() | ForEach-Object { '{0,-38} {1}' -f $_.Key, $_.Value }
    $distinct = @($v.Values | Sort-Object -Unique)
    if ($distinct.Count -ne 1) { Write-Error 'The versions differ.'; exit 1 }
    if ($Version -and $distinct[0] -ne $Version) {
        Write-Error "The files say $($distinct[0]) but the release is $Version."; exit 1
    }
    'Versions agree.'
    exit 0
}

$text = Get-Content -Raw $packageJson
$new = [regex]::Replace($text, '("version"\s*:\s*")[^"]+(")', "`${1}$Version`${2}", 1)
Set-Utf8NoBom $packageJson $new

foreach ($pair in @(@($desktopToml, 'package'), @($rootToml, 'workspace\.package'))) {
    $text = Get-Content -Raw $pair[0]
    $re = [regex]($sectionVersion -f $pair[1])
    if (-not $re.IsMatch($text)) { throw "No version found in $($pair[0])." }
    Set-Utf8NoBom $pair[0] ($re.Replace($text, "`${1}$Version`${3}", 1))
}
& $PSCommandPath -Check -Version $Version
