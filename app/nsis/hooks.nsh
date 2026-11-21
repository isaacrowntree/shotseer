; Siftshot installer hooks.
; Components (ffmpeg, AI runtime, AI model) are downloaded by the app itself at their latest
; versions on first run (Settings -> Components to update), so the installer stays small.
; Uninstalling removes those downloads; your library, settings and AI index are left alone.
!macro NSIS_HOOK_POSTUNINSTALL
  RMDir /r "$LOCALAPPDATA\siftshot\components"
!macroend
