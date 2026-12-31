; The Windows installer of Snip, built with NSIS (`makensis`) from the release workflow:
;
;   makensis -V2 -DVERSION=0.1.2 -DNAME=snip-win32-x64 -DSRCDIR=snip-win32-x64 packaging/windows/installer.nsi
;   → snip-win32-x64-setup.exe
;
; `-DNAME` is the release asset's name; the installer is `<NAME>-setup.exe`.
; Made for the Windows makensis: paths are written with backslashes, which it requires.
; Installs per user (no UAC prompt) into %LOCALAPPDATA%\Programs\Snip, with a Start Menu
; entry and an uninstaller; the FFmpeg build sits in `ffmpeg\` beside the executable, where
; `FfPaths::discover` looks first.

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef NAME
  !define NAME "snip"
!endif
!ifndef SRCDIR
  !define SRCDIR "."
!endif

Unicode True
!include "MUI2.nsh"
!include "FileFunc.nsh"
!define MUI_ICON "${__FILEDIR__}\..\..\crates\snip\assets\icon.ico"
!define MUI_UNICON "${__FILEDIR__}\..\..\crates\snip\assets\icon.ico"
!define MUI_ABORTWARNING

Name "Snip"
OutFile "${NAME}-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Snip"
InstallDirRegKey HKCU "Software\Snip" "InstallDir"
; per user: no administrator, no UAC prompt
RequestExecutionLevel user
SetCompressor /SOLID lzma

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Snip"
VIAddVersionKey "FileDescription" "Snip installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""


!define REGUNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snip"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Snip" SecSnip
  SetOutPath "$INSTDIR"
  File "${SRCDIR}\snip.exe"
  SetOutPath "$INSTDIR\ffmpeg"
  File /nonfatal "${SRCDIR}\ffmpeg\*.*"
  SetOutPath "$INSTDIR"

  CreateShortcut "$SMPROGRAMS\Snip.lnk" "$INSTDIR\snip.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "Software\Snip" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${REGUNINSTKEY}" "DisplayName" "Snip"
  WriteRegStr HKCU "${REGUNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${REGUNINSTKEY}" "DisplayIcon" "$INSTDIR\snip.exe"
  WriteRegStr HKCU "${REGUNINSTKEY}" "Publisher" ""
  WriteRegStr HKCU "${REGUNINSTKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${REGUNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegDWORD HKCU "${REGUNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${REGUNINSTKEY}" "NoRepair" 1
  ; the size Windows shows in "Apps & features", in KiB
  ${GetSize} "$INSTDIR" "/S=0 /M" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${REGUNINSTKEY}" "EstimatedSize" "$0"
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\Snip.lnk"
  RMDir /r "$INSTDIR"
  DeleteRegKey HKCU "${REGUNINSTKEY}"
  DeleteRegKey HKCU "Software\Snip"
SectionEnd
