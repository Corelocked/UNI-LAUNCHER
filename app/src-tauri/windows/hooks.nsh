; The taskbar (Smooth) comes with the installer. It replaces the one of Windows,
; so a new install asks once. Updates never ask, and a Smooth that is there
; already is taken over with all its settings.

!include LogicLib.nsh
!include WinVer.nsh

!macro NSIS_HOOK_POSTINSTALL
  ${If} $UpdateMode = 1
  ${OrIf} $PassiveMode = 1
  ${OrIf} ${FileExists} "$LOCALAPPDATA\Programs\Smooth\smooth.exe"
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --taskbar-update'
  ${ElseIfNot} ${Silent}
  ${AndIf} ${AtLeastBuild} 22000
    WriteRegDWORD HKCU "Software\Uni Launcher" "TaskbarOffered" 1
    MessageBox MB_YESNO|MB_ICONQUESTION "Set up the Uni Launcher taskbar too?$\r$\n$\r$\nIt takes the place of the Windows taskbar and Start menu, and brings Spotify, Discord calls, downloads, device batteries, floating videos and Windows settings.$\r$\n$\r$\nYou can switch it off at any time in Settings > Taskbar." IDNO taskbar_done
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --taskbar-setup'
    taskbar_done:
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Not when a newer installer takes the old version away first: then this runs
  ; where it lies, and otherwise from a copy in the temporary folder.
  ${If} $UpdateMode <> 1
  ${AndIf} $EXEDIR != $INSTDIR
  ${AndIf} $PassiveMode <> 1
  ${AndIfNot} ${Silent}
    ; It asks for itself whether it should go as well.
    ${If} ${FileExists} "$LOCALAPPDATA\Programs\Smooth\smooth.exe"
      ExecWait '"$LOCALAPPDATA\Programs\Smooth\smooth.exe" --uninstall'
    ${EndIf}
    DeleteRegKey HKCU "Software\Uni Launcher"
  ${EndIf}
!macroend
