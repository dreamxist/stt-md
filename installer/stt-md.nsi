; The Windows installer of stt-md. Per user: it needs no administrator, puts
; the app in %LOCALAPPDATA%\Programs\stt-md, adds it to the Start menu and,
; if the box on the last page stays ticked, to the apps that open at sign-in.
;
; makensis /DVERSION=0.6.0 /DEXE=path\to\stt-md.exe /DOUTFILE=stt-md-0.6.0-setup.exe installer\stt-md.nsi

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!ifndef VERSION
  !error "Pass /DVERSION=x.y.z"
!endif
!ifndef EXE
  !error "Pass /DEXE=path\to\stt-md.exe"
!endif
!ifndef OUTFILE
  !define OUTFILE "stt-md-${VERSION}-setup.exe"
!endif

!define APP "stt-md"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "Instalador de ${APP}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT"

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TITLE "Instalar ${APP} ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "${APP} graba tus reuniones (tu micrófono y lo que suena en el computador), las transcribe en este equipo y escribe una nota en Markdown con el resumen.$\r$\n$\r$\nLa primera vez que se abra descarga el modelo de transcripción (unos 575 MB) y te pide la API key de Gemini para los resúmenes."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES

!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP}.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Abrir ${APP} ahora"
; The second box of the finish page, borrowed for the sign-in option.
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Abrir ${APP} al iniciar sesión en Windows"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION Nothing
!define MUI_PAGE_CUSTOMFUNCTION_SHOW FinishShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE FinishLeave
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Spanish"

Var Upgrade

; A copy that is running holds its .exe open. `quit` closes it the way its
; menu does (a recording in progress stays queued for the next launch);
; taskkill is for one too old or too stuck to answer.
!macro CloseRunningApp
  ${If} ${FileExists} "$INSTDIR\${APP}.exe"
    nsExec::Exec '"$INSTDIR\${APP}.exe" quit'
    Pop $0
    Sleep 1500
  ${EndIf}
  nsExec::Exec 'taskkill /F /IM ${APP}.exe'
  Pop $0
!macroend

Function .onInit
  StrCpy $Upgrade "0"
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  ${If} $0 != ""
    StrCpy $Upgrade "1"
  ${EndIf}
FunctionEnd

; A first install opens at sign-in unless the box is cleared; an update keeps
; whatever was chosen before, in the installer or in the app.
Function FinishShow
  ${If} $Upgrade == "1"
    ReadRegStr $0 HKCU "${RUN_KEY}" "${APP}"
    ${If} $0 == ""
      ${NSD_Uncheck} $mui.FinishPage.ShowReadme
    ${EndIf}
  ${EndIf}
FunctionEnd

; Ticked, the app opens at sign-in; cleared, an earlier entry goes too.
Function FinishLeave
  ${NSD_GetState} $mui.FinishPage.ShowReadme $0
  ${If} $0 == ${BST_CHECKED}
    WriteRegStr HKCU "${RUN_KEY}" "${APP}" '"$INSTDIR\${APP}.exe"'
  ${Else}
    DeleteRegValue HKCU "${RUN_KEY}" "${APP}"
  ${EndIf}
FunctionEnd

Function Nothing
FunctionEnd

Section "stt-md" Main
  SectionIn RO
  SetOutPath "$INSTDIR"
  !insertmacro CloseRunningApp
  File "/oname=${APP}.exe" "${EXE}"
  File "/oname=LICENSE.txt" "..\LICENSE"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${APP}.exe" "" "$INSTDIR\${APP}.exe" 0

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "dreamxist"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/dreamxist/stt-md"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" '"$INSTDIR\${APP}.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  SectionGetSize ${Main} $0
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0
SectionEnd

; The recordings, the notes, the config and the model are the user's and stay
; where they are (%APPDATA%\stt-md, Documentos\stt-md-notes).
Section "Uninstall"
  !insertmacro CloseRunningApp
  Delete "$INSTDIR\${APP}.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  DeleteRegValue HKCU "${RUN_KEY}" "${APP}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
