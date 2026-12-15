; Installer of Unseal, compiled by build-setup.sh.
; The program goes to Program Files: there other programs of the user cannot replace it. Everything that belongs to one
; user (keys, manifests, launch at login) is made by the program itself in the profile of that user.
Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include WinVer.nsh
!include x64.nsh

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Unseal"
!define NETSH '"$SYSDIR\netsh.exe" advfirewall firewall'

Name "Unseal"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\Unseal"
RequestExecutionLevel admin
ManifestSupportedOS all
ManifestDPIAware true
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Unseal"
VIAddVersionKey FileDescription "Unseal Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright "GPL-3.0-only"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_WELCOMEPAGE_TEXT "Unseal unlocks the Bitwarden browser extension with your phone.$\r$\n$\r$\nIt will be installed for this PC. If Unseal is running, it will be closed and updated; your settings are kept."
!define MUI_FINISHPAGE_TEXT "Unseal stays in the taskbar next to the clock, perhaps behind the small arrow."
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start Unseal"
!define MUI_FINISHPAGE_RUN_FUNCTION Start
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Through the Explorer, so that Unseal gets the rights of the user and not those of this installer.
Function Start
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\unseal-agent.exe"'
FunctionEnd

!macro Init
  SetRegView 64
  SetShellVarContext all
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastBuild} 17763
    MessageBox MB_ICONSTOP "Unseal needs 64-bit Windows 10, version 1809 or later." /SD IDOK
    Abort
  ${EndIf}
  !insertmacro Init
FunctionEnd

Function un.onInit
  !insertmacro Init
FunctionEnd

; The browser starts unseal-nm-host again at once, and that starts the agent.
!macro Stop
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM unseal-agent.exe /IM unseal-nm-host.exe'
  Pop $0
  Sleep 300
!macroend

; A running program cannot be overwritten, but renamed.
!macro Replace FILE
  Delete "$INSTDIR\${FILE}.old"
  Rename "$INSTDIR\${FILE}" "$INSTDIR\${FILE}.old"
  File "${DIR}\${FILE}"
!macroend

Section
  SetOutPath "$INSTDIR"
  !insertmacro Stop
  !insertmacro Replace unseal-agent.exe
  !insertmacro Replace unseal-nm-host.exe
  !insertmacro Stop
  Delete /REBOOTOK "$INSTDIR\unseal-agent.exe.old"
  Delete /REBOOTOK "$INSTDIR\unseal-nm-host.exe.old"
  ; the cause would be a rename that waits for the next start, which nobody has to do now
  SetRebootFlag false
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Unseal.lnk" "$INSTDIR\unseal-agent.exe"

  ; The phone connects to this PC. The port is open only while a request waits, and only devices of the same network
  ; get through.
  nsExec::Exec '${NETSH} delete rule name="Unseal"'
  Pop $0
  nsExec::Exec '${NETSH} add rule name="Unseal" dir=in action=allow program="$INSTDIR\unseal-agent.exe" protocol=TCP remoteip=localsubnet profile=any'
  Pop $0
  ${If} $0 != 0
    DetailPrint "Windows Firewall was not changed. It will ask when the phone connects."
  ${EndIf}

  WriteRegStr HKLM "${UNINSTALL}" DisplayName "Unseal"
  WriteRegStr HKLM "${UNINSTALL}" DisplayVersion "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL}" DisplayIcon "$INSTDIR\unseal-agent.exe"
  WriteRegStr HKLM "${UNINSTALL}" Publisher "Unseal"
  WriteRegStr HKLM "${UNINSTALL}" InstallLocation "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL}" UninstallString '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINSTALL}" QuietUninstallString '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINSTALL}" EstimatedSize ${SIZE_KB}
  WriteRegDWORD HKLM "${UNINSTALL}" NoModify 1
  WriteRegDWORD HKLM "${UNINSTALL}" NoRepair 1
SectionEnd

; Cleans up for the user who runs it. Entries of other users of the PC lead nowhere afterwards and do no harm.
Section Uninstall
  StrCpy $1 ""
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also delete the saved keys and the connection to your phone?$\r$\n$\r$\nChoose No if you want to install Unseal again later." /SD IDNO IDNO +2
  StrCpy $1 " --data"
  ; first the browsers, so that they do not start it again
  ExecWait '"$INSTDIR\unseal-agent.exe" uninstall'
  !insertmacro Stop
  ${If} $1 != ""
    ExecWait '"$INSTDIR\unseal-agent.exe" uninstall$1'
  ${EndIf}
  nsExec::Exec '${NETSH} delete rule name="Unseal"'
  Pop $0
  Delete "$SMPROGRAMS\Unseal.lnk"
  Delete /REBOOTOK "$INSTDIR\unseal-agent.exe"
  Delete /REBOOTOK "$INSTDIR\unseal-nm-host.exe"
  Delete "$INSTDIR\*.old"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${UNINSTALL}"
SectionEnd
