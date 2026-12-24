Unicode true
Name "AIT Toolbox"
OutFile "${SETUP_OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\OpenAstronautics\AIT Toolbox"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUninstDetails show

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "Application"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File "/oname=ait-toolbox.exe" "${PAYLOAD_DIR}\ait-toolbox.exe"
  File "/oname=ait-toolbox-preflight.exe" "${PAYLOAD_DIR}\ait-toolbox-preflight.exe"
  File "/oname=README.md" "${PAYLOAD_DIR}\README.md"
  File "/oname=THIRD-PARTY-NOTICES.txt" "${PAYLOAD_DIR}\THIRD-PARTY-NOTICES.txt"
  File "/oname=THIRD-PARTY-LICENSES.zip" "${PAYLOAD_DIR}\THIRD-PARTY-LICENSES.zip"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateDirectory "$SMPROGRAMS\AIT Toolbox"
  CreateShortCut "$SMPROGRAMS\AIT Toolbox\AIT Toolbox.lnk" "$INSTDIR\ait-toolbox.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenAstronauticsAITToolbox" "DisplayName" "AIT Toolbox"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenAstronauticsAITToolbox" "DisplayVersion" "0.1.1"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenAstronauticsAITToolbox" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$INSTDIR\ait-toolbox.exe"
  Delete "$INSTDIR\ait-toolbox-preflight.exe"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\THIRD-PARTY-LICENSES.zip"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$SMPROGRAMS\AIT Toolbox\AIT Toolbox.lnk"
  RMDir "$SMPROGRAMS\AIT Toolbox"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenAstronauticsAITToolbox"
SectionEnd
