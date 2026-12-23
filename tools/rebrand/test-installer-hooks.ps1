# Checks apps/desktop/src-tauri/windows/installer-hooks.nsh, which removes the old AmericanAI
# program when RivoBot is installed over it and gives RivoBot its shortcuts. It builds the hook into
# a small test installer that looks for a made-up program "RivoBotHookTest" (never the real one),
# with a fake old uninstaller, and checks:
#   - an old copy elsewhere is removed; an old entry pointing at the new folder is left alone; no
#     old copy changes nothing;
#   - updating (/UPDATE, as the in-app updater does) with old Start menu and desktop shortcuts
#     leaves new ones pointing at the new exe, with the AppUserModelId; without an old desktop
#     shortcut no new one is made; /NS makes none.
# The Start menu and desktop are test folders under -Work, never the real ones. Only the test's
# own registry key is written, under HKCU, and it is removed again.
#
# The hook uses SetLnkAppUserModelId from the Tauri template's shell.nsh. Pass a copy with
# -TauriShell, or the script downloads it from the tauri-cli version the lockfile uses (2.13.1).
#
# Run: powershell -ExecutionPolicy Bypass -File tools\rebrand\test-installer-hooks.ps1 -MakeNsis <path to makensis.exe> -Work <empty folder> [-TauriShell <shell.nsh>]
param(
    [Parameter(Mandatory)] [string] $MakeNsis,
    [Parameter(Mandatory)] [string] $Work,
    [string] $TauriShell
)
$ErrorActionPreference = 'Stop'
$hooks = (Resolve-Path "$PSScriptRoot\..\..\apps\desktop\src-tauri\windows\installer-hooks.nsh").Path
New-Item -ItemType Directory -Force $Work | Out-Null
$Work = (Resolve-Path $Work).Path
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RivoBotHookTest'
$called = "$Work\called.txt"
$startMenu = "$Work\startmenu"
$desktop = "$Work\desktop"
$aumid = 'com.example.rivobothooktest'
$newExe = "$Work\new\rivobothooktest.exe"

if (-not $TauriShell) {
    New-Item -ItemType Directory -Force "$Work\tauri" | Out-Null
    $TauriShell = "$Work\tauri\shell.nsh"
    Invoke-WebRequest -UseBasicParsing -OutFile $TauriShell 'https://raw.githubusercontent.com/tauri-apps/tauri/tauri-cli-v2.13.1/crates/tauri-bundler/src/bundle/windows/nsis/includes/shell.nsh'
}
$TauriShell = (Resolve-Path $TauriShell).Path

# The fake old uninstaller notes its arguments, removes its entry and, like the real one without
# /UPDATE, its own shortcuts (here in the test folders).
@"
Unicode true
OutFile "$Work\fake-uninstall.exe"
RequestExecutionLevel user
SilentInstall silent
!include FileFunc.nsh
Section
  `${GetParameters} `$0
  FileOpen `$1 "$called" w
  FileWrite `$1 "`$0"
  FileClose `$1
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RivoBotHookTest"
  Delete "$startMenu\RivoBotHookTest.lnk"
  Delete "$desktop\RivoBotHookTest.lnk"
SectionEnd
"@ | Set-Content -Encoding utf8 "$Work\fake-uninstall.nsi"
# Declares what the Tauri template declares before the hook runs.
@"
Unicode true
OutFile "$Work\hook-test.exe"
RequestExecutionLevel user
SilentInstall silent
!include LogicLib.nsh
!include FileFunc.nsh
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"
!define PRODUCTNAME "RivoBotHookTestNew"
!define MAINBINARYNAME "rivobothooktest"
!define BUNDLEID "$aumid"
!define STARTMENUFOLDER ""
!define RIVOBOT_OLD_NAME "RivoBotHookTest"
!define RIVOBOT_SMPROGRAMS "$startMenu"
!define RIVOBOT_DESKTOP "$desktop"
!include "$hooks"
!include "$TauriShell"
Var UpdateMode
Var NoShortcutMode
Var AppStartMenuFolder
Section
  SetShellVarContext current
  StrCpy `$INSTDIR "$Work\new"
  `${GetParameters} `$R9
  StrCpy `$UpdateMode 0
  `${GetOptions} `$R9 "/UPDATE" `$R8
  `${IfNot} `${Errors}
    StrCpy `$UpdateMode 1
  `${EndIf}
  StrCpy `$NoShortcutMode 0
  `${GetOptions} `$R9 "/NS" `$R8
  `${IfNot} `${Errors}
    StrCpy `$NoShortcutMode 1
  `${EndIf}
  !insertmacro NSIS_HOOK_POSTINSTALL
SectionEnd
"@ | Set-Content -Encoding utf8 "$Work\hook-test.nsi"
& $MakeNsis -V2 "$Work\fake-uninstall.nsi"; if ($LASTEXITCODE) { throw 'makensis failed (fake uninstaller)' }
& $MakeNsis -V2 "$Work\hook-test.nsi"; if ($LASTEXITCODE) { throw 'makensis failed (hooks)' }

$wsh = New-Object -ComObject WScript.Shell
$shellApp = New-Object -ComObject Shell.Application

function New-OldShortcut([string] $path) {
    $lnk = $wsh.CreateShortcut($path)
    $lnk.TargetPath = "$Work\old\rivobothooktest.exe"
    $lnk.Save()
}

# Returns the problem with a new shortcut, or nothing if it is right.
function Test-NewShortcut([string] $path) {
    if (-not (Test-Path $path)) { return 'missing' }
    $target = $wsh.CreateShortcut($path).TargetPath
    if ($target -ne $newExe) { return "points at '$target'" }
    $item = $shellApp.NameSpace((Split-Path $path)).ParseName((Split-Path $path -Leaf))
    $id = $item.ExtendedProperty('System.AppUserModel.ID')
    if ($id -ne $aumid) { return "has AppUserModelId '$id'" }
}

function Invoke-Case([string] $location, [string[]] $oldShortcuts = @(), [string] $arguments = '') {
    Remove-Item $called -ErrorAction SilentlyContinue
    foreach ($dir in $startMenu, $desktop) {
        if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
        New-Item -ItemType Directory -Force $dir | Out-Null
    }
    foreach ($s in $oldShortcuts) { New-OldShortcut $s }
    if ($location) {
        New-Item -ItemType Directory -Force $location | Out-Null
        Copy-Item "$Work\fake-uninstall.exe" "$location\uninstall.exe" -Force
        New-Item -Path $key -Force | Out-Null
        New-ItemProperty -Path $key -Name UninstallString -Value "`"$location\uninstall.exe`"" -Force | Out-Null
        New-ItemProperty -Path $key -Name InstallLocation -Value "`"$location`"" -Force | Out-Null
    }
    $start = @{ FilePath = "$Work\hook-test.exe"; Wait = $true; PassThru = $true }
    if ($arguments) { $start.ArgumentList = $arguments }
    $p = Start-Process @start
    if ($p.ExitCode -ne 0) { throw "the test installer failed: $($p.ExitCode)" }
}

$oldStart = "$startMenu\RivoBotHookTest.lnk"
$oldDesktop = "$desktop\RivoBotHookTest.lnk"
$newStart = "$startMenu\RivoBotHookTestNew.lnk"
$newDesktop = "$desktop\RivoBotHookTestNew.lnk"
$failed = @()
$cases = 0
try {
    $cases++; Invoke-Case "$Work\old"
    if ((Get-Content $called -ErrorAction SilentlyContinue) -ne "/S _?=$Work\old") { $failed += 'old copy: the old uninstaller was not run silently in place' }
    if (Test-Path $key) { $failed += 'old copy: the uninstall entry is still there' }
    if (Test-Path "$Work\old") { $failed += 'old copy: the old folder is still there' }
    if ($r = Test-NewShortcut $newStart) { $failed += "old copy: the Start menu shortcut is $r" }
    if (Test-Path $newDesktop) { $failed += 'old copy, not updating: a desktop shortcut was made (the template decides that)' }

    $cases++; Invoke-Case "$Work\new"
    if (Test-Path $called) { $failed += 'same folder: the old uninstaller ran over the new install' }
    if (-not (Test-Path $key)) { $failed += 'same folder: the entry was removed' }
    Remove-Item $key -Recurse -Force

    $cases++; Invoke-Case ''
    if (Test-Path $called) { $failed += 'no old copy: something ran' }
    if ((Get-ChildItem $startMenu, $desktop).Count) { $failed += 'no old copy: a shortcut was made' }

    $cases++; Invoke-Case "$Work\old" @($oldStart, $oldDesktop) '/P /UPDATE'
    if ((Get-Content $called -ErrorAction SilentlyContinue) -ne "/S _?=$Work\old") { $failed += 'update: the old uninstaller was not run as "/S _?=<folder>"' }
    if ((Test-Path $oldStart) -or (Test-Path $oldDesktop)) { $failed += 'update: an old shortcut is still there' }
    if ($r = Test-NewShortcut $newStart) { $failed += "update: the Start menu shortcut is $r" }
    if ($r = Test-NewShortcut $newDesktop) { $failed += "update: the desktop shortcut is $r" }

    $cases++; Invoke-Case "$Work\old" @($oldStart) '/P /UPDATE'
    if ($r = Test-NewShortcut $newStart) { $failed += "update, no old desktop shortcut: the Start menu shortcut is $r" }
    if (Test-Path $newDesktop) { $failed += 'update, no old desktop shortcut: a desktop shortcut was made' }

    $cases++; Invoke-Case "$Work\old" @() '/P /UPDATE'
    if ($r = Test-NewShortcut $newStart) { $failed += "update, no old shortcuts: the Start menu shortcut is $r" }
    if (Test-Path $newDesktop) { $failed += 'update, no old shortcuts: a desktop shortcut was made' }

    $cases++; Invoke-Case "$Work\old" @($oldStart, $oldDesktop) '/P /UPDATE /NS'
    if ((Test-Path $newStart) -or (Test-Path $newDesktop)) { $failed += 'update with /NS: a shortcut was made' }
} finally {
    if (Test-Path $key) { Remove-Item $key -Recurse -Force }
}
if ($failed) { $failed | ForEach-Object { Write-Error $_ -ErrorAction Continue }; exit 1 }
"installer hooks: all $cases cases passed"
