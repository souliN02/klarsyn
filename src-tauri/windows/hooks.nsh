; What the installer does for the search service. Tauri's own script calls these, as administrator.
; nsExec runs a program without showing a console window.

!macro NSIS_HOOK_PREINSTALL
  ; An update can't replace the service while it is running. It is stopped by its name, because a
  ; program that is already in the chosen folder could be anybody's
  nsExec::Exec '"$SYSDIR\net.exe" stop KlarsynSearch'
  Pop $0
  Sleep 1000 ; the program itself ends a moment later, and until then it can't be replaced
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::Exec '"$INSTDIR\klarsyn-service.exe" install'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_OK|MB_ICONEXCLAMATION "The search service couldn't be installed, so Klarsyn can't search yet.$\n$\nIt only works in $PROGRAMFILES64, where other programs can't change it. Install Klarsyn again and keep the folder that is suggested." /SD IDOK
    SetErrorLevel 1
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec '"$INSTDIR\klarsyn-service.exe" uninstall'
  Pop $0
  Sleep 1000
!macroend
