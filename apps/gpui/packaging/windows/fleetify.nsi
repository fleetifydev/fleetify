; The Windows installer of the GPUI app, from the folder that
; scripts/native/package.mjs lays out. That script gives VERSION, STAGED and OUT.
;
; It takes the place of the Tauri app's installer: the same folder, the same keys
; in the registry and the same switches, which the updater passes
; (crates/fleetify-desktop/src/updater/package.rs):
;
;   /P       show how far it is, and ask nothing
;   /R       start Fleetify afterwards
;   /UPDATE  an update: leave the shortcuts as the user has them

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!define PROGRAM "Fleetify.exe"
; What the Tauri app calls its own.
!define FORMER "fleetify-app.exe"
!define PRODUCT "Software\Fleetify\Fleetify"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Fleetify"

Name "Fleetify"
OutFile "${OUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Fleetify"
InstallDirRegKey HKCU "${PRODUCT}" ""
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Fleetify"
VIAddVersionKey "FileDescription" "Fleetify"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 The Fleetify Authors"

Var IsPassive
Var Starts
Var IsUpdate

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!define MUI_FINISHPAGE_RUN "$INSTDIR\${PROGRAM}"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${GetParameters} $0
  StrCpy $IsPassive 0
  StrCpy $Starts 0
  StrCpy $IsUpdate 0
  ClearErrors
  ${GetOptions} $0 "/P" $1
  ${IfNot} ${Errors}
    StrCpy $IsPassive 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/R" $1
  ${IfNot} ${Errors}
    StrCpy $Starts 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate 1
  ${EndIf}
FunctionEnd

Function SkipIfPassive
  ${If} $IsPassive = 1
    Abort
  ${EndIf}
FunctionEnd

!macro LOOK_AT un program
  StrCpy $R0 "${program}"
  Call ${un}IsRunning
  Pop $R1
  IntOp $R4 $R4 + $R1
!macroend

; Leaves on the stack whether the program $R0 still runs: Windows lets nobody
; write to one that does.
!macro IS_RUNNING un
  Function ${un}IsRunning
    StrCpy $R1 0
    ${If} ${FileExists} "$INSTDIR\$R0"
      ClearErrors
      FileOpen $R2 "$INSTDIR\$R0" a
      ${If} ${Errors}
        StrCpy $R1 1
      ${Else}
        FileClose $R2
      ${EndIf}
    ${EndIf}
    Push $R1
  FunctionEnd

  ; Waits until nothing in the folder runs. An app that updates itself is about to
  ; end, which takes it ten seconds at most, and its MCP servers end with it.
  Function ${un}WaitUntilFree
    StrCpy $R3 0
    look:
      StrCpy $R4 0
      !insertmacro LOOK_AT "${un}" "${PROGRAM}"
      !insertmacro LOOK_AT "${un}" "${FORMER}"
      !insertmacro LOOK_AT "${un}" "fleet-memory-mcp.exe"
      !insertmacro LOOK_AT "${un}" "fleet-dispatch-mcp.exe"
      !insertmacro LOOK_AT "${un}" "fleet-reveng-mcp.exe"
      !insertmacro LOOK_AT "${un}" "fleet-browser-mcp.exe"
      ${If} $R4 = 0
        Return
      ${EndIf}
      IntOp $R3 $R3 + 1
      Sleep 500
      ; Half a minute for an update, and two seconds before a person is asked.
      ${If} $IsPassive = 1
      ${OrIf} ${Silent}
        IntCmp $R3 60 gives_up look gives_up
      ${EndIf}
      IntCmp $R3 4 asks look asks
    asks:
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Fleetify is still running. Quit it, then try again." IDCANCEL gives_up
      StrCpy $R3 0
      Goto look
    gives_up:
      ; The user keeps the version that is there.
      ${If} $Starts = 1
        Exec '"$INSTDIR\${PROGRAM}"'
      ${EndIf}
      SetErrorLevel 2
      Quit
  FunctionEnd
!macroend

!insertmacro IS_RUNNING ""
!insertmacro IS_RUNNING "un."

Section "Fleetify"
  SectionIn RO
  Call WaitUntilFree
  SetOutPath "$INSTDIR"
  File /r "${STAGED}\*"
  Delete "$INSTDIR\${FORMER}"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${PRODUCT}" "" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Fleetify"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" '"$INSTDIR\${PROGRAM}"'
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Fleetify"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" "$0"

  ; An update keeps to the shortcuts that are there. Those of the Tauri app have
  ; the same names, and lead to its program, which is gone.
  ${If} $IsUpdate = 0
  ${OrIf} ${FileExists} "$SMPROGRAMS\Fleetify.lnk"
    CreateShortcut "$SMPROGRAMS\Fleetify.lnk" "$INSTDIR\${PROGRAM}"
  ${EndIf}
  ${If} $IsUpdate = 0
  ${OrIf} ${FileExists} "$DESKTOP\Fleetify.lnk"
    CreateShortcut "$DESKTOP\Fleetify.lnk" "$INSTDIR\${PROGRAM}"
  ${EndIf}

  ${If} $IsPassive = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

Function .onInstSuccess
  ${If} $Starts = 1
    Exec '"$INSTDIR\${PROGRAM}"'
  ${EndIf}
FunctionEnd

Function un.onInit
  StrCpy $IsPassive 0
  StrCpy $Starts 0
FunctionEnd

Section "un.Fleetify"
  SectionIn RO
  Call un.WaitUntilFree
  Delete "$INSTDIR\${PROGRAM}"
  Delete "$INSTDIR\fleet-memory-mcp.exe"
  Delete "$INSTDIR\fleet-dispatch-mcp.exe"
  Delete "$INSTDIR\fleet-reveng-mcp.exe"
  Delete "$INSTDIR\fleet-browser-mcp.exe"
  Delete "$INSTDIR\package-format"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR\legal"
  ; Only if it is empty: the logs are in there.
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Fleetify.lnk"
  Delete "$DESKTOP\Fleetify.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "${PRODUCT}"
SectionEnd

; As in the Tauri app's uninstaller. The sessions, in the user's own folder, stay.
Section /o "un.Delete the application data"
  RMDir /r "$APPDATA\com.fleetify.app"
  RMDir /r "$LOCALAPPDATA\com.fleetify.app"
SectionEnd
