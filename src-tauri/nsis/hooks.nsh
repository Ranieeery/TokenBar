; Gives Claude Code its original statusLine back before tokenbar.exe is deleted.
; Manual upgrades also run the old uninstaller, without /UPDATE: the app reconnects by itself
; on its next start (see reconnect_after_upgrade in providers/claude.rs).
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-claude-hook'
  ${EndIf}
!macroend

!ifndef TOKENBAR_DATA_DIR
  !define TOKENBAR_DATA_DIR "$LOCALAPPDATA\TokenBar"
!endif

; Tauri's "Delete app data" only clears the WebView folder; settings and the OpenCode key live here.
; Keep in sync with the files written by config.rs and providers/claude.rs.
; claude-original-statusline.json and claude-chained-command.txt are left out on purpose: the app
; deletes them once the statusLine is restored, so if they still exist they are the only copy.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    Delete "${TOKENBAR_DATA_DIR}\settings.json"
    Delete "${TOKENBAR_DATA_DIR}\opencode_key.dat"
    Delete "${TOKENBAR_DATA_DIR}\opencode_key.txt"
    Delete "${TOKENBAR_DATA_DIR}\alert_state.json"
    Delete "${TOKENBAR_DATA_DIR}\notified_alerts.json"
    Delete "${TOKENBAR_DATA_DIR}\claude-statusline.json"
    Delete "${TOKENBAR_DATA_DIR}\claude-reconnect-after-upgrade"
    Delete "${TOKENBAR_DATA_DIR}\*.tmp.*"
    RMDir "${TOKENBAR_DATA_DIR}"
  ${EndIf}
!macroend
