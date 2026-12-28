; The installer for Windows. `scripts/build-installer.sh` compiles it, and defines
;
;   FILES    the folder with the files of the program, as they are in the zip
;   REMOVAL  a script that removes these files again
;   SIZE     of the files in KiB
;   NUMBER   the version
;   ARCH     x86_64 or i686
;   OUTPUT   the installer
;
; Without questions: /S, with /AllUsers or /CurrentUser, and /D=FOLDER at the end. The
; uninstaller has /S as well, and /Settings to remove what the user has made.

!define NAME "Ferro Commander"
!define SITE "https://github.com/yhchiu/ferro-commander"
!define ENTRY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"

Unicode true
ManifestDPIAware true
ManifestSupportedOS all
SetCompressor /SOLID lzma
Name "${NAME}"
OutFile "${OUTPUT}"
BrandingText "${NAME} ${NUMBER}"
ShowInstDetails nevershow
ShowUninstDetails nevershow

; The installer needs these at once. After the program, it would have to unpack that first.
ReserveFile /plugin nsDialogs.dll
ReserveFile /plugin System.dll
ReserveFile /plugin UserInfo.dll

; For everybody if the user is an administrator, or else only for the user.
!define MULTIUSER_MUI
!define MULTIUSER_NOUNINSTALL
!define MULTIUSER_EXECUTIONLEVEL Highest
!define MULTIUSER_INSTALLMODE_COMMANDLINE
!define MULTIUSER_INSTALLMODE_INSTDIR "${NAME}"
!define MULTIUSER_INSTALLMODE_INSTDIR_REGISTRY_KEY "${ENTRY}"
!define MULTIUSER_INSTALLMODE_INSTDIR_REGISTRY_VALUENAME InstallLocation
!define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_KEY "${ENTRY}"
!define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_VALUENAME InstallLocation
!define MULTIUSER_INSTALLMODE_FUNCTION AfterMode
!if ${ARCH} == x86_64
    !define MULTIUSER_USE_PROGRAMFILES64
    !define VIEW 64
    !define OTHER_VIEW 32
!else
    !define VIEW 32
    !define OTHER_VIEW 64
!endif

!include MultiUser.nsh
!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include Sections.nsh
!include WinVer.nsh
!include x64.nsh

!define MUI_ICON "..\icons\ferro-commander.ico"
!define MUI_UNICON "..\icons\ferro-commander.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP side.bmp
!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION Start

!insertmacro MULTIUSER_PAGE_INSTALLMODE
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES

; The first one is for everybody who has neither.
!insertmacro MUI_LANGUAGE English
!insertmacro MUI_LANGUAGE TradChinese

!macro TEXT NAME ENGLISH CHINESE
    LangString ${NAME} ${LANG_ENGLISH} "${ENGLISH}"
    LangString ${NAME} ${LANG_TRADCHINESE} "${CHINESE}"
!macroend
!insertmacro TEXT Menu "Entry in the start menu" "開始功能表捷徑"
!insertmacro TEXT Desktop "Icon on the desktop" "桌面捷徑"
!insertmacro TEXT Settings "My settings and passwords" "我的設定與密碼"
!insertmacro TEXT AboutProgram "The program and its plugins." "程式與外掛。"
!insertmacro TEXT AboutMenu "Starts the program from the start menu." \
    "從開始功能表啟動程式。"
!insertmacro TEXT AboutDesktop "Starts the program from the desktop." "從桌面啟動程式。"
!insertmacro TEXT AboutSettings \
    "Settings, servers, passwords, history and added plugins. They cannot be brought back." \
    "設定、伺服器、已存的密碼、瀏覽紀錄，以及自行加入的外掛。移除後無法復原。"
!insertmacro TEXT OldWindows "${NAME} needs Windows 7 or later." \
    "${NAME} 需要 Windows 7 以上的版本。"
!insertmacro TEXT Needs32Bit \
    "This installer is for 64-bit Windows. Please use the one whose name ends with “i686-setup”." \
    "這是 64 位元 Windows 的安裝程式，請改用檔名結尾為「i686-setup」的安裝程式。"
!insertmacro TEXT NeedsAdmin \
    "${NAME} was installed for everybody. Only an administrator can remove it." \
    "${NAME} 是安裝給所有使用者的，只有系統管理員才能移除。"
!insertmacro TEXT InUse \
    "${NAME} cannot be changed right now.$\n$\nPlease close it if it is running, and try again." \
    "目前無法變更 ${NAME}。$\n$\n如果程式正在執行，請先關閉，然後再試一次。"
!insertmacro TEXT CannotReplace "The version that is installed cannot be removed." \
    "無法移除目前安裝的版本。"

VIProductVersion "${NUMBER}.0"
!macro PROPERTIES LANGUAGE
    VIAddVersionKey /LANG=${LANGUAGE} ProductName "${NAME}"
    VIAddVersionKey /LANG=${LANGUAGE} ProductVersion "${NUMBER}"
    VIAddVersionKey /LANG=${LANGUAGE} FileVersion "${NUMBER}"
    VIAddVersionKey /LANG=${LANGUAGE} FileDescription "${NAME}"
    VIAddVersionKey /LANG=${LANGUAGE} LegalCopyright "Copyright (C) Yu-Hsiung Chiu, GPL-3.0-only"
!macroend
!insertmacro PROPERTIES ${LANG_ENGLISH}
!insertmacro PROPERTIES ${LANG_TRADCHINESE}

; What the command line asks for.
Var Folder

; Nobody can write to a program that is running. Otherwise half of a version would remain.
!macro WAIT_UNTIL_CLOSED FOLDER
    ${Do}
        ${IfNot} ${FileExists} "${FOLDER}\ferrocmd.exe"
            ${Break}
        ${EndIf}
        ClearErrors
        FileOpen $0 "${FOLDER}\ferrocmd.exe" a
        ${IfNot} ${Errors}
            FileClose $0
            ${Break}
        ${EndIf}
        ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(InUse)" /SD IDCANCEL IDCANCEL`
            Abort
        ${EndIf}
    ${Loop}
!macroend

; Its own uninstaller knows best what an older version has brought.
!macro REMOVE_OLDER REGISTRY
    SetRegView ${REGISTRY}
    ReadRegStr $1 SHCTX "${ENTRY}" InstallLocation
    ${If} $1 != ""
    ${AndIf} ${FileExists} "$1\uninstall.exe"
        !insertmacro WAIT_UNTIL_CLOSED $1
        ClearErrors
        ExecWait '"$1\uninstall.exe" /S _?=$1' $2
        ${If} ${Errors}
        ${OrIf} $2 <> 0
            MessageBox MB_OK|MB_ICONSTOP "$(CannotReplace)" /SD IDOK
            Abort
        ${EndIf}
        ; This is what it cannot do while it runs.
        Delete "$1\uninstall.exe"
        RMDir $1
    ${EndIf}
!macroend

Section "${NAME}" PROGRAM
    SectionIn RO
    ; Both kinds would share the entries in the menus.
    ${If} ${RunningX64}
        !insertmacro REMOVE_OLDER ${OTHER_VIEW}
    ${EndIf}
    !insertmacro REMOVE_OLDER ${VIEW}
    SetRegView ${VIEW}
    !insertmacro WAIT_UNTIL_CLOSED $INSTDIR

    SetOutPath $INSTDIR
    File /r "${FILES}\*"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    WriteRegStr SHCTX "${ENTRY}" DisplayName "${NAME}"
    WriteRegStr SHCTX "${ENTRY}" DisplayVersion "${NUMBER}"
    WriteRegStr SHCTX "${ENTRY}" DisplayIcon "$INSTDIR\ferrocmd.exe,0"
    WriteRegStr SHCTX "${ENTRY}" Publisher "Arthur Chiu"
    WriteRegStr SHCTX "${ENTRY}" URLInfoAbout "${SITE}"
    WriteRegStr SHCTX "${ENTRY}" InstallLocation $INSTDIR
    WriteRegStr SHCTX "${ENTRY}" UninstallString '"$INSTDIR\uninstall.exe"'
    WriteRegStr SHCTX "${ENTRY}" QuietUninstallString '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD SHCTX "${ENTRY}" EstimatedSize ${SIZE}
    WriteRegDWORD SHCTX "${ENTRY}" NoModify 1
    WriteRegDWORD SHCTX "${ENTRY}" NoRepair 1
SectionEnd

Section "$(Menu)" MENU
    CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\ferrocmd.exe"
SectionEnd

Section /o "$(Desktop)" DESKTOP
    CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\ferrocmd.exe"
SectionEnd

Section "un.${NAME}" REMOVE_PROGRAM
    SectionIn RO
    !insertmacro WAIT_UNTIL_CLOSED $INSTDIR
    !include "${REMOVAL}"
    Delete "$INSTDIR\uninstall.exe"
    RMDir $INSTDIR
    ; Somebody may have copied the folder.
    ReadRegStr $0 SHCTX "${ENTRY}" InstallLocation
    ${If} $0 == $INSTDIR
        Delete "$SMPROGRAMS\${NAME}.lnk"
        Delete "$DESKTOP\${NAME}.lnk"
        DeleteRegKey SHCTX "${ENTRY}"
    ${EndIf}
SectionEnd

Section /o "un.$(Settings)" REMOVE_SETTINGS
    SetShellVarContext current
    RMDir /r "$APPDATA\${NAME}"
    RMDir /r "$LOCALAPPDATA\${NAME}"
    ; The passwords, see secrets.rs.
    System::Call 'advapi32::CredEnumerateW(w "${NAME}/*", i 0, *i .r0, *p .r1) i .r2'
    ${If} $2 <> 0
        ${While} $0 > 0
            IntOp $0 $0 - 1
            IntOp $3 $0 * ${NSIS_PTR_SIZE}
            IntPtrOp $3 $1 + $3
            System::Call '*$3(p .r4)'
            System::Call '*$4(i, i .r5, w .r6)'
            ; Never the password of another program.
            StrCpy $7 $6 16
            ${If} $7 == "${NAME}/"
                System::Call 'advapi32::CredDeleteW(w r6, i r5, i 0)'
            ${EndIf}
        ${EndWhile}
        System::Call 'advapi32::CredFree(p r1)'
    ${EndIf}
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${PROGRAM} "$(AboutProgram)"
    !insertmacro MUI_DESCRIPTION_TEXT ${MENU} "$(AboutMenu)"
    !insertmacro MUI_DESCRIPTION_TEXT ${DESKTOP} "$(AboutDesktop)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END
!insertmacro MUI_UNFUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${REMOVE_PROGRAM} "$(AboutProgram)"
    !insertmacro MUI_DESCRIPTION_TEXT ${REMOVE_SETTINGS} "$(AboutSettings)"
!insertmacro MUI_UNFUNCTION_DESCRIPTION_END

Function .onInit
    ${IfNot} ${AtLeastWin7}
        MessageBox MB_OK|MB_ICONSTOP "$(OldWindows)" /SD IDOK
        SetErrorLevel 2
        Quit
    ${EndIf}
    !if ${ARCH} == x86_64
        ${IfNot} ${RunningX64}
            MessageBox MB_OK|MB_ICONSTOP "$(Needs32Bit)" /SD IDOK
            SetErrorLevel 2
            Quit
        ${EndIf}
    !endif
    SetRegView ${VIEW}
    StrCpy $Folder $INSTDIR
    !insertmacro MULTIUSER_INIT
FunctionEnd

; Runs when it is known, or changes, for whom the program is.
Function AfterMode
    ${If} $Folder != ""
        StrCpy $INSTDIR $Folder
    ${EndIf}
    ; An update keeps the entries that are there, and does not bring back the others.
    StrCpy $0 ""
    ${If} ${RunningX64}
        SetRegView ${OTHER_VIEW}
        ReadRegStr $0 SHCTX "${ENTRY}" InstallLocation
        SetRegView ${VIEW}
    ${EndIf}
    ReadRegStr $1 SHCTX "${ENTRY}" InstallLocation
    ${If} "$0$1" == ""
    ${OrIf} ${FileExists} "$SMPROGRAMS\${NAME}.lnk"
        !insertmacro SelectSection ${MENU}
    ${Else}
        !insertmacro UnselectSection ${MENU}
    ${EndIf}
    ${If} ${FileExists} "$DESKTOP\${NAME}.lnk"
        !insertmacro SelectSection ${DESKTOP}
    ${Else}
        !insertmacro UnselectSection ${DESKTOP}
    ${EndIf}
FunctionEnd

; The desktop starts it, so that it does not get the rights of the installer. Files could not
; be dragged to it from other programs otherwise.
Function Start
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\ferrocmd.exe"'
FunctionEnd

Function un.onInit
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 /Settings $1
    ${IfNot} ${Errors}
        !insertmacro SelectSection ${REMOVE_SETTINGS}
    ${EndIf}

    SetRegView ${VIEW}
    SetShellVarContext current
    ReadRegStr $0 HKCU "${ENTRY}" InstallLocation
    ${If} $0 != $INSTDIR
        ReadRegStr $0 HKLM "${ENTRY}" InstallLocation
        ${If} $0 == $INSTDIR
            SetShellVarContext all
            UserInfo::GetAccountType
            Pop $0
            ${If} $0 != Admin
                MessageBox MB_OK|MB_ICONSTOP "$(NeedsAdmin)" /SD IDOK
                SetErrorLevel 2
                Quit
            ${EndIf}
        ${EndIf}
    ${EndIf}
FunctionEnd
