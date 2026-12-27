; Per-user Windows NSIS Setup Installer for wire
; Homepage: https://github.com/ishatxt/wire
; Usage: makensis /DVERSION=3.1.0 /DBINARY_PATH=..\target\release\wire.exe /DOUT_FILE=..\dist\wire-windows-amd64-setup.exe packaging\wire.nsi

!ifndef VERSION
  !define VERSION "3.1.0"
!endif
!ifndef BINARY_PATH
  !define BINARY_PATH "..\target\release\wire.exe"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\dist\wire-windows-amd64-setup.exe"
!endif

!define APP_NAME "wire"
!define APP_EXE "wire.exe"
!define APP_PUBLISHER "ishatxt"
!define APP_URL "https://github.com/ishatxt/wire"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\wire"
!define HWND_BROADCAST 0xFFFF
!define WM_SETTINGCHANGE 0x001A
!define SMTO_ABORTIFHUNG 0x0002

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user

Name "${APP_NAME} v${VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\wire"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
BrandingText "wire — ${APP_URL}"

!include "MUI2.nsh"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch wire Control Center"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Trim a single leading/trailing semicolon from $0
Function TrimSemicolons
  Exch $0
  Push $1
  loop_lead:
    StrCpy $1 $0 1
    StrCmp $1 ";" 0 done_lead
    StrCpy $0 $0 "" 1
    Goto loop_lead
  done_lead:
  loop_trail:
    StrCpy $1 $0 1 -1
    StrCmp $1 ";" 0 done_trail
    StrCpy $0 $0 -1
    Goto loop_trail
  done_trail:
  Pop $1
  Exch $0
FunctionEnd

Function un.TrimSemicolons
  Exch $0
  Push $1
  loop_lead:
    StrCpy $1 $0 1
    StrCmp $1 ";" 0 done_lead
    StrCpy $0 $0 "" 1
    Goto loop_lead
  done_lead:
  loop_trail:
    StrCpy $1 $0 1 -1
    StrCmp $1 ";" 0 done_trail
    StrCpy $0 $0 -1
    Goto loop_trail
  done_trail:
  Pop $1
  Exch $0
FunctionEnd

; Append $INSTDIR to HKCU\Environment\Path if not already present
Function AddToUserPath
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5

  ReadRegStr $0 HKCU "Environment" "Path"
  StrCmp $0 "" write_only

  StrLen $1 $0
  StrLen $2 $INSTDIR
  StrCpy $3 0
  check_loop:
    IntOp $4 $3 + $2
    IntCmp $4 $1 0 0 not_found
    StrCpy $5 $0 $2 $3
    StrCmp $5 $INSTDIR already_present
    IntOp $3 $3 + 1
    Goto check_loop

  not_found:
    StrCpy $0 "$0;$INSTDIR"
    Goto save_path

  write_only:
    StrCpy $0 "$INSTDIR"

  save_path:
    WriteRegExpandStr HKCU "Environment" "Path" "$0"
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000

  already_present:
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

; Remove $INSTDIR from HKCU\Environment\Path cleanly
Function un.RemoveFromUserPath
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  Push $7

  ReadRegStr $0 HKCU "Environment" "Path"
  StrCmp $0 "" done

  StrLen $1 $0
  StrLen $2 $INSTDIR
  StrCpy $3 0
  StrCpy $6 ""
  find_loop:
    IntOp $4 $3 + $2
    IntCmp $4 $1 0 0 no_match
    StrCpy $5 $0 $2 $3
    StrCmp $5 $INSTDIR found
    IntOp $3 $3 + 1
    Goto find_loop

  found:
    StrCpy $6 $0 $3 0
    StrCpy $7 $0 "" $4
    StrCpy $0 "$6;$7"
    loop_double:
      Push $0
      Call un.TrimSemicolons
      Pop $0
      ; Collapse any double semicolon introduced by removal
      StrLen $1 $0
      StrCpy $3 0
      dbl_loop:
        IntOp $4 $3 + 2
        IntCmp $4 $1 0 0 save_clean
        StrCpy $5 $0 2 $3
        StrCmp $5 ";;" 0 next_dbl
        StrCpy $6 $0 $3 0
        IntOp $4 $3 + 1
        StrCpy $7 $0 "" $4
        StrCpy $0 "$6$7"
        Goto loop_double
      next_dbl:
        IntOp $3 $3 + 1
        Goto dbl_loop

  save_clean:
    WriteRegExpandStr HKCU "Environment" "Path" "$0"
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000

  no_match:
  done:
  Pop $7
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

Section "wire (Required)" SecCore
  SectionIn RO
  SetOutPath "$INSTDIR"

  ; Close any running instance cleanly before overwriting wire.exe
  ExecWait 'taskkill /F /IM ${APP_EXE}'

  File "${BINARY_PATH}"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Start Menu shortcuts
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe"

  ; Add/Remove Programs registration (HKCU per-user)
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "${APP_URL}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "HelpLink" "${APP_URL}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1

  Call AddToUserPath
SectionEnd

Section "Desktop Shortcut" SecDesktop
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} "Installs wire.exe, Start Menu shortcuts, and adds wire to your user PATH."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Adds a wire shortcut to your Desktop."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  ExecWait 'taskkill /F /IM ${APP_EXE}'

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"
  Delete "$DESKTOP\${APP_NAME}.lnk"

  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "wire"
  Call un.RemoveFromUserPath
SectionEnd
