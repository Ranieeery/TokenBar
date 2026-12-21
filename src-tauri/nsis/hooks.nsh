; Gives Claude Code its original statusLine back before tokenbar.exe is deleted.
; Manual upgrades also run the old uninstaller, without /UPDATE: the app reconnects by itself
; on its next start (see reconnect_after_upgrade in providers/claude.rs).
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-claude-hook'
  ${EndIf}
!macroend
