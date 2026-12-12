; GSpot's NSIS installer hooks, set in tauri.conf.json > bundle > windows > nsis > installerHooks.
; Tauri's installer.nsi (tauri-bundler of @tauri-apps/cli 2.12.2) inserts each macro in its place.
;
; GSpot 0.2.8 renamed the program file from grammarlama.exe to GSpot.exe (tauri.windows.conf.json >
; mainBinaryName; blind-test row #31: the shortcut tooltip said "grammarlama"). Tauri's template
; already deletes the old file, moves the Start menu and desktop shortcuts to the new file and
; writes the new name into the uninstall entry. These hooks do the rest:
;   PREINSTALL     Tauri closes only a running GSpot.exe. A running grammarlama.exe (0.2.7 and
;                  older) kept its file open, so the old file stayed and two copies could run.
;   POSTINSTALL    a GSpot shortcut pinned to the taskbar points to the new file.
;   PREUNINSTALL   the uninstaller also removes an old grammarlama.exe.
; The hooks are inserted inside the template's sections, where its variables and macros exist.

!define GSPOT_OLD_EXE "grammarlama.exe"

!macro NSIS_HOOK_PREINSTALL
  nsis_tauri_utils::FindProcessCurrentUser "${GSPOT_OLD_EXE}"
  Pop $R0
  ${If} $R0 = 0
    ${If} $PassiveMode <> 1
    ${AndIfNot} ${Silent}
      nsis_tauri_utils::StrReplace "$(appRunningOkKill)" "{{product_name}}" "${PRODUCTNAME}"
      Pop $R1
      MessageBox MB_OKCANCEL $R1 /SD IDOK IDOK gspot_close_old
      Abort
      gspot_close_old:
    ${EndIf}
    nsis_tauri_utils::KillProcessCurrentUser "${GSPOT_OLD_EXE}"
    Pop $R0
    ; TerminateProcess returns before the process is gone; its file stays open until then.
    StrCpy $R2 0
    ${Do}
      Sleep 250
      IntOp $R2 $R2 + 1
      nsis_tauri_utils::FindProcessCurrentUser "${GSPOT_OLD_EXE}"
      Pop $R0
      ${If} $R0 <> 0
      ${OrIf} $R2 >= 20
        ${ExitDo}
      ${EndIf}
    ${Loop}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  StrCpy $R3 "$APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\${PRODUCTNAME}.lnk"
  ${If} ${FileExists} "$R3"
    !insertmacro IsShortcutTarget "$R3" "$INSTDIR\${GSPOT_OLD_EXE}"
    Pop $0
    ${If} $0 = 1
      !insertmacro SetShortcutTarget "$R3" "$INSTDIR\${MAINBINARYNAME}.exe"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\${GSPOT_OLD_EXE}"
!macroend
