<#
.SYNOPSIS
    Runs every repository check and prints one pass/fail line per step.

.DESCRIPTION
    Rust workspace (repository root):
        cargo fmt --all -- --check
        cargo clippy --workspace --all-targets -- -D warnings   (skipped with -Quick)
        cargo test --workspace
    Desktop front end (apps/desktop):
        pnpm typecheck
        pnpm test
        pnpm lint:tokens

    Every step runs even if an earlier one failed, so one run shows the whole
    picture. All cargo steps share one target directory. The exit code is 0
    only if every step that ran passed; skipped steps are listed as skipped.

    Not covered: the Tauri command layer in apps/desktop/src-tauri (excluded
    from the workspace; run `cargo test` there) and `pnpm tauri build`.

.PARAMETER Quick
    Skip clippy, the slowest step.

.PARAMETER TargetDir
    Cargo target directory used by every cargo step. Defaults to
    $env:CARGO_TARGET_DIR, else "target" under the repository root.
    Agents working in parallel should pass their own, e.g. target/agent-<name>.

.PARAMETER SkipDesktop
    Skip the three pnpm steps.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -Quick
.EXAMPLE
    .\scripts\check.ps1 -TargetDir target\agent-docs
#>
[CmdletBinding()]
param(
    [switch]$Quick,
    [string]$TargetDir,
    [switch]$SkipDesktop
)

$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$desktop = Join-Path $root 'apps\desktop'

if (-not $TargetDir) {
    if ($env:CARGO_TARGET_DIR) { $TargetDir = $env:CARGO_TARGET_DIR } else { $TargetDir = 'target' }
}
if (-not [System.IO.Path]::IsPathRooted($TargetDir)) { $TargetDir = Join-Path $root $TargetDir }

$results = New-Object System.Collections.Generic.List[object]

function Invoke-CheckStep {
    param(
        [string]$Name,
        [string]$Directory,
        [string]$Exe,
        [string[]]$Arguments
    )
    Write-Host ''
    Write-Host ("==> {0}" -f $Name) -ForegroundColor Cyan
    Write-Host ("    {0} {1}  (in {2})" -f $Exe, ($Arguments -join ' '), $Directory) -ForegroundColor DarkGray
    if (-not (Get-Command $Exe -ErrorAction SilentlyContinue)) {
        Write-Host ("    {0} not found on PATH" -f $Exe) -ForegroundColor Red
        $results.Add([pscustomobject]@{ Step = $Name; Result = 'FAIL'; Seconds = 0; Note = "$Exe not found" })
        return
    }
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    Push-Location $Directory
    try {
        & $Exe @Arguments
        $code = $LASTEXITCODE
    } catch {
        Write-Host $_ -ForegroundColor Red
        $code = 1
    } finally {
        Pop-Location
    }
    $watch.Stop()
    $secs = [math]::Round($watch.Elapsed.TotalSeconds)
    if ($code -eq 0) {
        $results.Add([pscustomobject]@{ Step = $Name; Result = 'PASS'; Seconds = $secs; Note = '' })
    } else {
        $results.Add([pscustomobject]@{ Step = $Name; Result = 'FAIL'; Seconds = $secs; Note = "exit code $code" })
    }
}

function Add-Skipped {
    param([string]$Name, [string]$Why)
    $results.Add([pscustomobject]@{ Step = $Name; Result = 'SKIP'; Seconds = 0; Note = $Why })
}

Write-Host ("Repository:  {0}" -f $root)
Write-Host ("Target dir:  {0}" -f $TargetDir)

$cargoTarget = @('--target-dir', $TargetDir)

Invoke-CheckStep -Name 'cargo fmt --check' -Directory $root -Exe 'cargo' -Arguments @('fmt', '--all', '--', '--check')

if ($Quick) {
    Add-Skipped -Name 'cargo clippy' -Why '-Quick'
} else {
    Invoke-CheckStep -Name 'cargo clippy' -Directory $root -Exe 'cargo' -Arguments (@('clippy', '--workspace', '--all-targets') + $cargoTarget + @('--', '-D', 'warnings'))
}

Invoke-CheckStep -Name 'cargo test' -Directory $root -Exe 'cargo' -Arguments (@('test', '--workspace') + $cargoTarget)

if ($SkipDesktop) {
    foreach ($s in 'pnpm typecheck', 'pnpm test', 'pnpm lint:tokens') { Add-Skipped -Name $s -Why '-SkipDesktop' }
} elseif (-not (Test-Path (Join-Path $desktop 'node_modules'))) {
    foreach ($s in 'pnpm typecheck', 'pnpm test', 'pnpm lint:tokens') {
        $results.Add([pscustomobject]@{ Step = $s; Result = 'FAIL'; Seconds = 0; Note = 'apps/desktop/node_modules missing: run pnpm install there' })
    }
} else {
    Invoke-CheckStep -Name 'pnpm typecheck' -Directory $desktop -Exe 'pnpm' -Arguments @('typecheck')
    Invoke-CheckStep -Name 'pnpm test' -Directory $desktop -Exe 'pnpm' -Arguments @('test')
    Invoke-CheckStep -Name 'pnpm lint:tokens' -Directory $desktop -Exe 'pnpm' -Arguments @('lint:tokens')
}

Write-Host ''
Write-Host 'Summary' -ForegroundColor Cyan
foreach ($r in $results) {
    $colour = switch ($r.Result) { 'PASS' { 'Green' } 'FAIL' { 'Red' } default { 'Yellow' } }
    $line = '  {0,-4}  {1,-20} {2,5}s  {3}' -f $r.Result, $r.Step, $r.Seconds, $r.Note
    Write-Host $line -ForegroundColor $colour
}

$failed = @($results | Where-Object { $_.Result -eq 'FAIL' }).Count
$skipped = @($results | Where-Object { $_.Result -eq 'SKIP' }).Count
Write-Host ''
if ($failed -gt 0) {
    Write-Host ("{0} step(s) failed, {1} skipped." -f $failed, $skipped) -ForegroundColor Red
    exit 1
}
Write-Host ("All steps that ran passed ({0} skipped)." -f $skipped) -ForegroundColor Green
exit 0
