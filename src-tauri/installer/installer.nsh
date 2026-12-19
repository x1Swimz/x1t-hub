; NSIS hooks for X1T Hub.
; Sidecars (backend-engine.exe, x1t-cli.exe, x1t-overlay.exe) can outlive the
; main window after a crash or force-kill and keep VCRUNTIME140.dll and other
; sidecar DLLs mapped, which makes the installer fail with
; "Error opening file for writing". Terminate them before files are copied.
!macro NSIS_HOOK_PREINSTALL
  nsExec::Exec 'taskkill /F /T /IM x1t-hub.exe'
  Pop $0
  nsExec::Exec 'taskkill /F /T /IM backend-engine.exe'
  Pop $0
  nsExec::Exec 'taskkill /F /T /IM x1t-cli.exe'
  Pop $0
  nsExec::Exec 'taskkill /F /T /IM x1t-overlay.exe'
  Pop $0
  nsExec::Exec 'taskkill /F /T /IM presentmon.exe'
  Pop $0
  Sleep 600
!macroend
