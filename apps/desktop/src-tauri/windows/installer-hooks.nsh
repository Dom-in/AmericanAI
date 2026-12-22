; Installer hooks (bundle > windows > nsis > installerHooks in tauri.conf.json).
;
; RivoBot was called AmericanAI before 0.1.5. The installer finds an earlier install by its
; product name (the uninstall entry and folder are named after it), so updating 0.1.4 to 0.1.5
; would leave the old AmericanAI program next to RivoBot. After RivoBot is installed, this runs
; the old program's own uninstaller silently, which removes its program files, Start menu and
; desktop shortcuts and its entry in Settings > Apps.
;
; The data is not touched: both names use the same data folder (%APPDATA%\com.americanai.desktop,
; from the unchanged identifier), and the old uninstaller deletes it only when it is given
; /DELETEAPPDATA, which is never passed here.

!ifndef RIVOBOT_OLD_NAME ; a test may name another program
  !define RIVOBOT_OLD_NAME "AmericanAI" ; rebrand:keep: product name of 0.1.4 and older
!endif
!define RIVOBOT_OLD_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${RIVOBOT_OLD_NAME}"

!macro NSIS_HOOK_POSTINSTALL
  Push $R0
  Push $R1
  Push $R2
  ReadRegStr $R0 SHCTX "${RIVOBOT_OLD_KEY}" "UninstallString"
  ReadRegStr $R1 SHCTX "${RIVOBOT_OLD_KEY}" "InstallLocation"
  ; Both values are written with quotes around them.
  StrCpy $R2 $R1 1
  ${If} $R2 == '"'
    StrCpy $R1 $R1 -1 1
  ${EndIf}
  ${If} $R0 != ""
  ${AndIf} $R1 != ""
    ${If} $R1 == $INSTDIR
      ; RivoBot was put into the old folder: running the old uninstaller would remove it again.
      DetailPrint "The old ${RIVOBOT_OLD_NAME} entry points at this folder; it is left for you to remove in Settings > Apps."
    ${Else}
      DetailPrint "Removing the old ${RIVOBOT_OLD_NAME} program from $R1. Your data stays."
      ClearErrors
      ; _?= runs the uninstaller in place, so ExecWait waits until it has finished.
      ExecWait '$R0 /S _?=$R1' $R2
      ${If} ${Errors}
      ${OrIf} $R2 <> 0
        DetailPrint "The old ${RIVOBOT_OLD_NAME} program could not be removed (exit code $R2). Remove it in Settings > Apps; your data is not affected."
      ${Else}
        ; With _?= the uninstaller cannot delete itself.
        Delete "$R1\uninstall.exe"
        RMDir "$R1"
      ${EndIf}
    ${EndIf}
  ${EndIf}
  Pop $R2
  Pop $R1
  Pop $R0
!macroend
