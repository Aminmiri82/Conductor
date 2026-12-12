Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
Name "Conductor"
OutFile "..\..\native\target\packages\Conductor_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\Conductor"
InstallDirRegKey HKCU "Software\Conductor" ""
RequestExecutionLevel user
Icon "..\..\native\icons\release\icon.ico"
SetCompressor /SOLID lzma
!define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\Conductor"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\conductor.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Conductor"
  SetOutPath "$INSTDIR"
  SetOverwrite try
  retry:
    ClearErrors
    File "..\..\native\target\release\conductor.exe"
    IfErrors 0 installed
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Quit Conductor and choose Retry to install the update." /SD IDCANCEL IDRETRY retry
    Abort
  installed:
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Conductor.lnk" "$INSTDIR\conductor.exe"
  WriteRegStr HKCU "Software\Conductor" "" "$INSTDIR"
  WriteRegStr HKCU "${UninstallKey}" "DisplayName" "Conductor"
  WriteRegStr HKCU "${UninstallKey}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UninstallKey}" "Publisher" "Yara Miri"
  WriteRegStr HKCU "${UninstallKey}" "DisplayIcon" "$INSTDIR\conductor.exe"
  WriteRegStr HKCU "${UninstallKey}" "UninstallString" '"$INSTDIR\uninstall.exe"'
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\Conductor.lnk"
  Delete "$INSTDIR\conductor.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UninstallKey}"
  DeleteRegKey HKCU "Software\Conductor"
SectionEnd
