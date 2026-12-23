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
;
; Shortcuts. The in-app updater starts the installer with /UPDATE. In that mode the Tauri template
; (tauri-cli 2.13.1, shortcuts.nsh) only updates a shortcut that already exists, and RivoBot.lnk
; does not exist yet: 0.1.4's are AmericanAI.lnk, not RivoBot.lnk, and the old uninstaller deletes them.
; So this hook notes whether there was an old desktop shortcut before running it, and afterwards
; creates RivoBot.lnk the way the template does: the Start menu one always (Windows needs it, with
; the AppUserModelId, to show notifications), the desktop one only if there was an old one.
; Without /UPDATE the template has already made the Start menu shortcut and handles the desktop
; one itself (finish page checkbox, or always when silent or passive), so only a missing Start
; menu shortcut is added then. /NS (no shortcuts) is respected.
;
; The old uninstaller is run without /UPDATE on purpose. With /UPDATE it would keep its
; shortcuts (AmericanAI.lnk next to RivoBot.lnk), taskbar and Start pins and its autostart entry,
; all pointing at the americanai.exe it has just deleted. Without it, it unpins and deletes them, and clears the jump
; list of the shared AppUserModelId, which only holds recent items and refills with use.

!ifndef RIVOBOT_OLD_NAME ; a test may name another program
  !define RIVOBOT_OLD_NAME "AmericanAI" ; rebrand:keep: product name of 0.1.4 and older
!endif
!define RIVOBOT_OLD_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${RIVOBOT_OLD_NAME}"
; A test points these at its own folders, never at the real Start menu and desktop.
!ifndef RIVOBOT_SMPROGRAMS
  !define RIVOBOT_SMPROGRAMS "$SMPROGRAMS"
!endif
!ifndef RIVOBOT_DESKTOP
  !define RIVOBOT_DESKTOP "$DESKTOP"
!endif

!macro NSIS_HOOK_POSTINSTALL
  Push $R0
  Push $R1
  Push $R2
  Push $R3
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
      ; Before the old uninstaller deletes it: was there an old desktop shortcut?
      StrCpy $R3 0
      ${If} ${FileExists} "${RIVOBOT_DESKTOP}\${RIVOBOT_OLD_NAME}.lnk"
        StrCpy $R3 1
      ${EndIf}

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

      ; Also when the old uninstaller failed: RivoBot needs its own shortcuts.
      ${If} $NoShortcutMode <> 1
        ; SetLnkAppUserModelId uses $0-$5.
        Push $0
        Push $1
        Push $2
        Push $3
        Push $4
        Push $5
        ; Start menu, where CreateOrUpdateStartMenuShortcut puts it.
        !if "${STARTMENUFOLDER}" != ""
          ${IfNot} ${FileExists} "${RIVOBOT_SMPROGRAMS}\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
            CreateDirectory "${RIVOBOT_SMPROGRAMS}\$AppStartMenuFolder"
            CreateShortcut "${RIVOBOT_SMPROGRAMS}\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
            !insertmacro SetLnkAppUserModelId "${RIVOBOT_SMPROGRAMS}\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
          ${EndIf}
        !else
          ${IfNot} ${FileExists} "${RIVOBOT_SMPROGRAMS}\${PRODUCTNAME}.lnk"
            CreateShortcut "${RIVOBOT_SMPROGRAMS}\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
            !insertmacro SetLnkAppUserModelId "${RIVOBOT_SMPROGRAMS}\${PRODUCTNAME}.lnk"
          ${EndIf}
        !endif
        ; Desktop: only when updating (otherwise the template has handled it) and only if there
        ; was an old one.
        ${If} $UpdateMode = 1
        ${AndIf} $R3 = 1
        ${AndIfNot} ${FileExists} "${RIVOBOT_DESKTOP}\${PRODUCTNAME}.lnk"
          CreateShortcut "${RIVOBOT_DESKTOP}\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
          !insertmacro SetLnkAppUserModelId "${RIVOBOT_DESKTOP}\${PRODUCTNAME}.lnk"
        ${EndIf}
        Pop $5
        Pop $4
        Pop $3
        Pop $2
        Pop $1
        Pop $0
      ${EndIf}
    ${EndIf}
  ${EndIf}
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
!macroend
