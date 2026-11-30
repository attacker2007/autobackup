!macro NSIS_HOOK_PREINSTALL
  ; Ensure any background rclone daemon from a previous install is stopped before overwriting binaries
  nsExec::ExecToLog 'taskkill /F /IM rclone-x86_64-pc-windows-msvc.exe'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'taskkill /F /IM rclone-x86_64-pc-windows-msvc.exe'
!macroend
