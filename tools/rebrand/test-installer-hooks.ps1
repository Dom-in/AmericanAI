# Checks apps/desktop/src-tauri/windows/installer-hooks.nsh, which removes the old AmericanAI
# program when RivoBot is installed over it. It builds the hook into a small test installer that
# looks for a made-up program "RivoBotHookTest" (never the real one), with a fake old uninstaller,
# and checks three cases: an old copy elsewhere is removed, an old entry pointing at the new folder
# is left alone, and no old copy changes nothing. Only the test's own registry key is written,
# under HKCU, and it is removed again.
#
# Run: powershell -ExecutionPolicy Bypass -File tools\rebrand\test-installer-hooks.ps1 -MakeNsis <path to makensis.exe> -Work <empty folder>
param(
    [Parameter(Mandatory)] [string] $MakeNsis,
    [Parameter(Mandatory)] [string] $Work
)
$ErrorActionPreference = 'Stop'
$hooks = (Resolve-Path "$PSScriptRoot\..\..\apps\desktop\src-tauri\windows\installer-hooks.nsh").Path
New-Item -ItemType Directory -Force $Work | Out-Null
$Work = (Resolve-Path $Work).Path
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RivoBotHookTest'
$called = "$Work\called.txt"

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
SectionEnd
"@ | Set-Content -Encoding utf8 "$Work\fake-uninstall.nsi"
@"
Unicode true
OutFile "$Work\hook-test.exe"
RequestExecutionLevel user
SilentInstall silent
!include LogicLib.nsh
!define RIVOBOT_OLD_NAME "RivoBotHookTest"
!include "$hooks"
Section
  SetShellVarContext current
  StrCpy `$INSTDIR "$Work\new"
  !insertmacro NSIS_HOOK_POSTINSTALL
SectionEnd
"@ | Set-Content -Encoding utf8 "$Work\hook-test.nsi"
& $MakeNsis -V2 "$Work\fake-uninstall.nsi"; if ($LASTEXITCODE) { throw 'makensis failed (fake uninstaller)' }
& $MakeNsis -V2 "$Work\hook-test.nsi"; if ($LASTEXITCODE) { throw 'makensis failed (hooks)' }

function Invoke-Case([string] $location) {
    Remove-Item $called -ErrorAction SilentlyContinue
    if ($location) {
        New-Item -ItemType Directory -Force $location | Out-Null
        Copy-Item "$Work\fake-uninstall.exe" "$location\uninstall.exe" -Force
        New-Item -Path $key -Force | Out-Null
        New-ItemProperty -Path $key -Name UninstallString -Value "`"$location\uninstall.exe`"" -Force | Out-Null
        New-ItemProperty -Path $key -Name InstallLocation -Value "`"$location`"" -Force | Out-Null
    }
    $p = Start-Process -FilePath "$Work\hook-test.exe" -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "the test installer failed: $($p.ExitCode)" }
}

$failed = @()
try {
    Invoke-Case "$Work\old"
    if ((Get-Content $called -ErrorAction SilentlyContinue) -ne "/S _?=$Work\old") { $failed += 'old copy: the old uninstaller was not run silently in place' }
    if (Test-Path $key) { $failed += 'old copy: the uninstall entry is still there' }
    if (Test-Path "$Work\old") { $failed += 'old copy: the old folder is still there' }

    Invoke-Case "$Work\new"
    if (Test-Path $called) { $failed += 'same folder: the old uninstaller ran over the new install' }
    if (-not (Test-Path $key)) { $failed += 'same folder: the entry was removed' }
    Remove-Item $key -Recurse -Force

    Invoke-Case ''
    if (Test-Path $called) { $failed += 'no old copy: something ran' }
} finally {
    if (Test-Path $key) { Remove-Item $key -Recurse -Force }
}
if ($failed) { $failed | ForEach-Object { Write-Error $_ -ErrorAction Continue }; exit 1 }
'installer hooks: all 3 cases passed'
