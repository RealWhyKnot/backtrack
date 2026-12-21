Unicode true

!ifndef VERSION | VIVERSION | PAYLOAD | OUTFILE | LICENSEFILE
	!error "Build with installer\build.ps1"
!endif

!define APPNAME "Backtrack"
!define EXENAME "backtrack.exe"
!define UNINSTALLER "Uninstall.exe"
!define PUBLISHER "WhyKnot"
!define UNINSTALL_SUBKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Backtrack"
!define RUN_SUBKEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUN_VALUE "Backtrack"
!define WEBVIEW2 "Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
!define WEBVIEW2_URL "https://developer.microsoft.com/microsoft-edge/webview2/"

Name "${APPNAME}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\Backtrack"
InstallDirRegKey HKCU "${UNINSTALL_SUBKEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true
BrandingText "Backtrack ${VERSION}"

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!ifdef ICON
	!define MUI_ICON "${ICON}"
	!define MUI_UNICON "${ICON}"
!endif
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXENAME}"
!define MUI_FINISHPAGE_RUN_TEXT "Start Backtrack"

Var Autostart
Var AutostartChosen
Var AutostartBox
Var Purge
Var PurgeBox

!insertmacro MUI_PAGE_LICENSE "${LICENSEFILE}"
!insertmacro MUI_PAGE_DIRECTORY
Page custom OptionsPage OptionsLeave
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
UninstPage custom un.OptionsPage un.OptionsLeave
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

VIProductVersion "${VIVERSION}"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${APPNAME} Setup"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 WhyKnot"

!macro CloseBacktrack EXE WAITFOR
	nsExec::Exec '"${EXE}" --quit'
	Pop $0
	System::Call 'kernel32::SetEnvironmentVariable(t "BACKTRACK_SETUP_EXE", t "${WAITFOR}")'
	${Do}
		nsExec::Exec `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$exes = $$env:BACKTRACK_SETUP_EXE -split '\|'; $$until = (Get-Date).AddSeconds(15); while (Get-Process -Name backtrack -ErrorAction SilentlyContinue | Where-Object { $$exes -contains $$_.Path }) { if ((Get-Date) -gt $$until) { exit 1 }; Start-Sleep -Milliseconds 250 }; exit 0"`
		Pop $0
		${If} $0 == 0
			${Break}
		${EndIf}
		${If} ${Silent}
			SetErrorLevel 5
			Quit
		${EndIf}
		MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Backtrack is still running. Quit it from its tray icon, then choose Retry." IDRETRY +2
		Quit
	${Loop}
!macroend

Function .onInit
	StrCpy $AutostartChosen 0
	StrCpy $Autostart 1
	Call CheckWebView2
FunctionEnd

Function un.onInit
	StrCpy $Purge 0
	${GetParameters} $R0
	ClearErrors
	${GetOptions} $R0 "/PURGE" $R1
	${IfNot} ${Errors}
		StrCpy $Purge 1
	${EndIf}
FunctionEnd

Function CheckWebView2
	${IfNot} ${Silent}
		SetRegView 64
		ReadRegStr $0 HKLM "SOFTWARE\${WEBVIEW2}" "pv"
		SetRegView 32
		${If} $0 == ""
		${OrIf} $0 == "0.0.0.0"
			ReadRegStr $0 HKLM "SOFTWARE\${WEBVIEW2}" "pv"
		${EndIf}
		SetRegView lastused
		${If} $0 == ""
		${OrIf} $0 == "0.0.0.0"
			ReadRegStr $0 HKCU "Software\${WEBVIEW2}" "pv"
		${EndIf}
		${If} $0 == ""
		${OrIf} $0 == "0.0.0.0"
			MessageBox MB_OK|MB_ICONINFORMATION "This PC doesn't have the Microsoft Edge WebView2 Runtime. Backtrack draws its window without it, but switches to it if the graphics card can't draw a page. Setup will still install Backtrack.$\r$\n$\r$\nYou can get the runtime from ${WEBVIEW2_URL}."
		${EndIf}
	${EndIf}
FunctionEnd

Function OptionsPage
	${If} $AutostartChosen == 0
		${If} ${FileExists} "$INSTDIR\${EXENAME}"
			ReadRegStr $0 HKCU "${RUN_SUBKEY}" "${RUN_VALUE}"
			${If} $0 == ""
				StrCpy $Autostart 0
			${EndIf}
		${EndIf}
	${EndIf}
	!insertmacro MUI_HEADER_TEXT "Options" "Choose whether Backtrack starts with Windows."
	nsDialogs::Create 1018
	Pop $0
	${NSD_CreateCheckbox} 0 0 100% 12u "Start Backtrack with Windows"
	Pop $AutostartBox
	${If} $Autostart == 1
		${NSD_Check} $AutostartBox
	${EndIf}
	${NSD_CreateLabel} 0 20u 100% 30u "Backtrack runs in the tray and keeps the last few minutes of your game so you can save them. You can change this later in Settings."
	Pop $0
	nsDialogs::Show
FunctionEnd

Function OptionsLeave
	${NSD_GetState} $AutostartBox $Autostart
	${If} $Autostart != 1
		StrCpy $Autostart 0
	${EndIf}
	StrCpy $AutostartChosen 1
FunctionEnd

Function un.OptionsPage
	!insertmacro MUI_HEADER_TEXT "Your settings" "Choose whether to keep Backtrack's settings."
	nsDialogs::Create 1018
	Pop $0
	${NSD_CreateCheckbox} 0 0 100% 12u "Also delete Backtrack's settings, library and logs"
	Pop $PurgeBox
	${If} $Purge == 1
		${NSD_Check} $PurgeBox
	${EndIf}
	${NSD_CreateLabel} 0 20u 100% 20u "Your clips stay where they are either way."
	Pop $0
	nsDialogs::Show
FunctionEnd

Function un.OptionsLeave
	${NSD_GetState} $PurgeBox $Purge
	${If} $Purge != 1
		StrCpy $Purge 0
	${EndIf}
FunctionEnd

Section "Install"
	InitPluginsDir
	File "/oname=$PLUGINSDIR\${EXENAME}" "${PAYLOAD}\${EXENAME}"
	ReadRegStr $R5 HKCU "${RUN_SUBKEY}" "${RUN_VALUE}"
	StrCpy $R6 0
	${If} ${FileExists} "$INSTDIR\${EXENAME}"
		StrCpy $R6 1
	${EndIf}

	ReadRegStr $R8 HKCU "${UNINSTALL_SUBKEY}" "InstallLocation"
	StrCpy $R9 "$INSTDIR\${EXENAME}"
	${If} $R8 != ""
	${AndIf} $R8 != $INSTDIR
		StrCpy $R9 "$R9|$R8\${EXENAME}"
	${EndIf}
	DetailPrint "Closing Backtrack"
	!insertmacro CloseBacktrack "$PLUGINSDIR\${EXENAME}" "$R9"

	StrCpy $0 $R8
	${If} $0 != ""
	${AndIf} $0 != $INSTDIR
	${AndIf} ${FileExists} "$0\${UNINSTALLER}"
		DetailPrint "Removing the copy in $0"
		StrCpy $R6 1
		ExecWait '"$0\${UNINSTALLER}" /S _?=$0' $1
		${If} $1 != 0
			DetailPrint "The old uninstaller returned $1"
		${EndIf}
		Delete "$0\${UNINSTALLER}"
		RMDir "$0"
	${EndIf}

	SetOutPath "$INSTDIR"
	File "${PAYLOAD}\${EXENAME}"
	File "/oname=LICENSE.txt" "${LICENSEFILE}"
	WriteUninstaller "$INSTDIR\${UNINSTALLER}"

	${If} ${Silent}
	${AndIf} $R6 == 1
		${If} $R5 != ""
			StrCpy $R7 "--register"
		${Else}
			StrCpy $R7 "--register --keep-autostart"
		${EndIf}
	${ElseIf} $Autostart == 1
		StrCpy $R7 "--register"
	${Else}
		StrCpy $R7 "--register --no-autostart"
	${EndIf}
	DetailPrint "Adding the Start menu shortcut and Open with entries"
	nsExec::ExecToLog /TIMEOUT=60000 '"$INSTDIR\${EXENAME}" $R7'
	Pop $0
	${If} $0 != 0
		DetailPrint "That didn't finish ($0). Run backtrack.exe --register to try again."
	${EndIf}

	WriteRegStr HKCU "${UNINSTALL_SUBKEY}" "DisplayName" "${APPNAME}"
	WriteRegStr HKCU "${UNINSTALL_SUBKEY}" "DisplayVersion" "${VERSION}"
	WriteRegStr HKCU "${UNINSTALL_SUBKEY}" "DisplayIcon" "$INSTDIR\${EXENAME},0"
	WriteRegStr HKCU "${UNINSTALL_SUBKEY}" "Publisher" "${PUBLISHER}"
	WriteRegStr HKCU "${UNINSTALL_SUBKEY}" "InstallLocation" "$INSTDIR"
	WriteRegStr HKCU "${UNINSTALL_SUBKEY}" "UninstallString" '"$INSTDIR\${UNINSTALLER}"'
	WriteRegStr HKCU "${UNINSTALL_SUBKEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTALLER}" /S'
	WriteRegDWORD HKCU "${UNINSTALL_SUBKEY}" "NoModify" 1
	WriteRegDWORD HKCU "${UNINSTALL_SUBKEY}" "NoRepair" 1
	${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
	WriteRegDWORD HKCU "${UNINSTALL_SUBKEY}" "EstimatedSize" $0
SectionEnd

Section "Uninstall"
	DetailPrint "Closing Backtrack"
	!insertmacro CloseBacktrack "$INSTDIR\${EXENAME}" "$INSTDIR\${EXENAME}"

	${If} $Purge == 1
		StrCpy $R7 "--unregister --purge"
	${Else}
		StrCpy $R7 "--unregister"
	${EndIf}
	DetailPrint "Removing the Start menu shortcut and Open with entries"
	nsExec::ExecToLog /TIMEOUT=60000 '"$INSTDIR\${EXENAME}" $R7'
	Pop $0
	${If} $0 != 0
		DetailPrint "That didn't finish ($0)."
	${EndIf}
	DeleteRegValue HKCU "${RUN_SUBKEY}" "${RUN_VALUE}"

	Delete "$INSTDIR\${EXENAME}"
	Delete "$INSTDIR\LICENSE.txt"
	Delete "$INSTDIR\${UNINSTALLER}"
	RMDir "$INSTDIR"
	DeleteRegKey HKCU "${UNINSTALL_SUBKEY}"
SectionEnd
