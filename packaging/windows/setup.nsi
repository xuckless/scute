; Scute's Windows setup, a cargo-packager template (packaging/packager.json names it; what stands in
; double braces is filled in by cargo-packager).
; Derived from cargo-packager 0.11.8's installer.nsi (Tauri Programme, CrabNebula Ltd.; Apache-2.0 OR MIT, used under
; Apache-2.0, see NOTICE): its registry keys, folders and signing are kept, so a setup of today updates one of before.
;
; One window, no wizard: say what will happen, do it, start Scute. For this person alone, so Windows asks for no admin.
; Sizes, places, colours and words are packaging/installers.json, written to setup.nsh by scripts/brand.py.
;   /S installs or removes without a window; /D=C:\folder (last, no quotes) picks the folder.

Unicode true
; Drawn at the display's own scale: undeclared, Windows would stretch the whole window and blur it.
ManifestDPIAware true
XPStyle on
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include LogicLib.nsh
!include WinMessages.nsh
!include nsDialogs.nsh
!include x64.nsh

!define VERSION "{{version}}"
!define PRODUCT "{{product_name}}"
!define PROGRAM "{{main_binary_name}}.exe"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define PRODUCTKEY "Software\\{{manufacturer}}\${PRODUCT}"
!define PLUGINSPATH "{{additional_plugins_path}}"
!define SIGN "{{uninstaller_sign_cmd}}"

{{#each language_files}}
!include /CHARSET=UTF8 "{{this}}"
{{/each}}

!if "${PLUGINSPATH}" != ""
  !addplugindir "${PLUGINSPATH}"
!endif
!if "${SIGN}" != ""
  !uninstfinalize '${SIGN}'
!endif

Name "${PRODUCT}"
Caption "${WORD_WINDOW}"
UninstallCaption "${WORD_WINDOW}"
BrandingText " "
OutFile "{{out_file}}"
Icon "{{installer_icon}}"
UninstallIcon "{{installer_icon}}"
VIProductVersion "{{version_with_build}}"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "${PRODUCT}"
VIAddVersionKey "LegalCopyright" "{{copyright}}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
InstProgressFlags smooth
ShowInstDetails nevershow
ShowUninstDetails nevershow
AutoCloseWindow true
LoadLanguageFile "${NSISDIR}\Contrib\Language files\English.nlf"

Var Dpi
Var TitleFont
Var TextFont
; How this version compares with the one installed: 1 newer, 0 the same, -1 older, * none here (StartWords).
Var Found
; The tick the files of the version before were set aside under; empty until then.
Var Aside
Var FolderLink
Var SettingsCheck
Var DeleteSettings
; The working page's title.
Var WorkingLine

Page custom StartPage
Page instfiles "" WorkingPage
Page custom DonePage StartScute
UninstPage custom un.StartPage un.ReadChoice
UninstPage instfiles "" un.WorkingPage

; ---- Drawing: every place is an At_... row of setup.nsh, in pixels at 100 %.

!macro Scaled out pixels
  IntOp ${out} ${pixels} * $Dpi
  IntOp ${out} ${out} / 96
!macroend

; Uses $R1 to $R4. 0x34: keep the order and the focus, and take up a changed frame.
!macro Place window x y w h
  !insertmacro Scaled $R1 ${x}
  !insertmacro Scaled $R2 ${y}
  !insertmacro Scaled $R3 ${w}
  !insertmacro Scaled $R4 ${h}
  System::Call 'user32::SetWindowPos(p ${window}, p 0, i R1, i R2, i R3, i R4, i 0x34)'
!macroend

!macro Dress window font colour
  SendMessage ${window} ${WM_SETFONT} ${font} 1
  SetCtlColors ${window} ${colour} ${COLOUR_GROUND}
!macroend

; A line of text on the page, left in $0.
!macro Line text font colour place
  ${NSD_CreateLabel} 0 0 0 0 "${text}"
  Pop $0
  !insertmacro Dress $0 ${font} ${colour}
  !insertmacro At_${place} $0
!macroend

!macro Blank
  nsDialogs::Create 1018
  Pop $0
  SetCtlColors $0 ${COLOUR_INK} ${COLOUR_GROUND}
!macroend

!macro Button id text
  GetDlgItem $0 $HWNDPARENT ${id}
  SendMessage $0 ${WM_SETTEXT} 0 "STR:${text}"
  EnableWindow $0 1
  ShowWindow $0 ${SW_SHOW}
!macroend

; The first button does what the page says and has the focus, so Enter does it.
!macro Buttons go leave
  !insertmacro Button 2 "${leave}"
  !insertmacro Button 1 "${go}"
  SendMessage $HWNDPARENT ${WM_NEXTDLGCTL} $0 1
!macroend

; The window, once, before its first page: our size, night, the picture at the side, the two buttons beside it.
!macro Window un
Function ${un}onGUIInit
  System::Call 'user32::GetDC(p 0)p.r0'
  System::Call 'gdi32::GetDeviceCaps(p r0, i 88)i.r1'
  System::Call 'user32::ReleaseDC(p 0, p r0)'
  StrCpy $Dpi $1

  InitPluginsDir
  File "/oname=$PLUGINSDIR\${FONT_TITLE_FILE}" "${ART}\..\..\assets\fonts\${FONT_TITLE_FILE}"
  File "/oname=$PLUGINSDIR\${FONT_TEXT_FILE}" "${ART}\..\..\assets\fonts\${FONT_TEXT_FILE}"
  ; 0x10: for this program alone, nothing is installed.
  System::Call 'gdi32::AddFontResourceExW(w "$PLUGINSDIR\${FONT_TITLE_FILE}", i 0x10, p 0)'
  System::Call 'gdi32::AddFontResourceExW(w "$PLUGINSDIR\${FONT_TEXT_FILE}", i 0x10, p 0)'
  CreateFont $TitleFont "${FONT_TITLE}" ${FONT_TITLE_POINTS} 400
  CreateFont $TextFont "${FONT_TEXT}" ${FONT_TEXT_POINTS} 400

  ; The frame is what the window has around its inside now; the middle of the screen is where it goes.
  System::Call '*(i, i, i, i)p.r9'
  System::Call 'user32::GetWindowRect(p $HWNDPARENT, p r9)'
  System::Call '*$9(i.r1, i.r2, i.r3, i.r4)'
  System::Call 'user32::GetClientRect(p $HWNDPARENT, p r9)'
  System::Call '*$9(i, i, i.r5, i.r6)'
  System::Free $9
  !insertmacro Scaled $R1 ${WINDOW_WIDE}
  !insertmacro Scaled $R2 ${WINDOW_HIGH}
  IntOp $3 $3 - $1
  IntOp $3 $3 - $5
  IntOp $3 $3 + $R1
  IntOp $4 $4 - $2
  IntOp $4 $4 - $6
  IntOp $4 $4 + $R2
  System::Call 'user32::GetSystemMetrics(i 0)i.r1'
  System::Call 'user32::GetSystemMetrics(i 1)i.r2'
  IntOp $1 $1 - $3
  IntOp $1 $1 / 2
  IntOp $2 $2 - $4
  IntOp $2 $2 / 2
  System::Call 'user32::SetWindowPos(p $HWNDPARENT, p 0, i r1, i r2, i r3, i r4, i 0x14)'
  SetCtlColors $HWNDPARENT ${COLOUR_INK} ${COLOUR_GROUND}
  ; The title bar in the same night, where Windows can (11 and later; before that the calls do nothing). 20: light
  ; words on it, 35: its colour, which Windows takes as blue, green, red.
  System::Call 'dwmapi::DwmSetWindowAttribute(p $HWNDPARENT, i 20, *i 1, i 4)'
  !insertmacro Bgr $1 ${COLOUR_GROUND}
  System::Call 'dwmapi::DwmSetWindowAttribute(p $HWNDPARENT, i 35, *i r1, i 4)'

  ; What NSIS draws in every window and we don't: its words, lines (one has no number), and the way back. Out of the
  ; window rather than hidden: NSIS shows its own controls again at every page.
  StrCpy $0 0
  ${Do}
    FindWindow $0 "" "" $HWNDPARENT $0
    ${If} $0 = 0
      ${ExitDo}
    ${EndIf}
    System::Call 'user32::GetDlgCtrlID(p r0)i.r1'
    ${If} $1 <> 1
    ${AndIf} $1 <> 2
    ${AndIf} $1 <> 1018
      System::Call 'user32::SetWindowPos(p r0, p 0, i -9999, i -9999, i 0, i 0, i 0x14)'
    ${EndIf}
  ${Loop}

  !insertmacro SidePicture
  System::Call 'user32::LoadImage(p 0, t "$PLUGINSDIR\side.bmp", i 0, i 0, i 0, i 0x10)p.r1'
  ; A child window that shows a bitmap at its own size.
  System::Call 'user32::CreateWindowEx(i 0, t "STATIC", t "", i 0x5000000E, i 0, i 0, i 0, i 0, p $HWNDPARENT, p 0, p 0, p 0)p.r0'
  SendMessage $0 0x172 0 $1

  ; NSIS puts each page where its window 1018 is.
  GetDlgItem $0 $HWNDPARENT 1018
  !insertmacro At_page $0
  GetDlgItem $0 $HWNDPARENT 1
  !insertmacro At_go $0
  !insertmacro Dress $0 $TextFont ${COLOUR_INK}
  GetDlgItem $0 $HWNDPARENT 2
  !insertmacro At_leave $0
  !insertmacro Dress $0 $TextFont ${COLOUR_INK}
FunctionEnd
!macroend

; The page while files are written: what is being done, over a flat bar.
!macro Working un text
Function ${un}WorkingPage
  FindWindow $1 "#32770" "" $HWNDPARENT
  SetCtlColors $1 ${COLOUR_INK} ${COLOUR_GROUND}
  !insertmacro At_page $1
  ; NSIS writes each file's name in its own line, so what is being done stands in one of ours.
  GetDlgItem $0 $1 1006
  ShowWindow $0 ${SW_HIDE}
  System::Call 'user32::CreateWindowEx(i 0, t "STATIC", t "${text}", i 0x50000000, i 0, i 0, i 0, i 0, p r1, p 0, p 0, p 0)p.r0'
  StrCpy $WorkingLine $0
  !insertmacro Dress $0 $TitleFont ${COLOUR_INK}
  !insertmacro At_title $0
  GetDlgItem $0 $1 1016
  ShowWindow $0 ${SW_HIDE}
  GetDlgItem $0 $1 1027
  ShowWindow $0 ${SW_HIDE}
  GetDlgItem $0 $1 1004
  ; Windows' own bar is green and takes no colour; without its theme it takes ours, and its sunken edge goes too.
  System::Call 'uxtheme::SetWindowTheme(p r0, w " ", w " ")'
  System::Call 'user32::GetWindowLong(p r0, i -16)i.r2'
  IntOp $2 $2 & 0xFF7FFFFF
  System::Call 'user32::SetWindowLong(p r0, i -16, i r2)'
  System::Call 'user32::SetWindowLong(p r0, i -20, i 0)'
  !insertmacro Bgr $2 ${COLOUR_BAR}
  SendMessage $0 0x409 0 $2
  !insertmacro Bgr $2 ${COLOUR_TRACK}
  SendMessage $0 0x2001 0 $2
  !insertmacro At_bar $0
  GetDlgItem $0 $HWNDPARENT 1
  ShowWindow $0 ${SW_HIDE}
  GetDlgItem $0 $HWNDPARENT 2
  ShowWindow $0 ${SW_HIDE}
FunctionEnd
!macroend

; Windows' order of a colour (blue, green, red) from ours. Uses $R1.
!macro Bgr out colour
  IntOp ${out} 0x${colour} & 0xFF
  IntOp ${out} ${out} << 16
  IntOp $R1 0x${colour} & 0xFF00
  IntOp ${out} ${out} | $R1
  IntOp $R1 0x${colour} >> 16
  IntOp ${out} ${out} | $R1
!macroend

!insertmacro Window .
!insertmacro Window un.
!insertmacro Working "" "${WORD_INSTALLING}"
!insertmacro Working un. "${WORD_REMOVING}"

; ---- The setup's pages.

Function StartPage
  !insertmacro Blank
  !insertmacro StartWords $Found $R8 $R9
  !insertmacro Line $R8 $TitleFont ${COLOUR_INK} title
  !insertmacro Line "${WORD_FOLDER_LABEL}" $TextFont ${COLOUR_DIM} folder_label
  ${NSD_CreateLink} 0 0 0 0 "$INSTDIR"
  Pop $FolderLink
  !insertmacro Dress $FolderLink $TextFont ${COLOUR_LINK}
  !insertmacro At_folder $FolderLink
  ${NSD_OnClick} $FolderLink PickFolder
  !insertmacro Buttons $R9 "${WORD_CANCEL}"
  nsDialogs::Show
FunctionEnd

Function PickFolder
  Pop $0
  nsDialogs::SelectFolderDialog "${WORD_FOLDER_PICK}" $INSTDIR
  Pop $0
  ${If} $0 == error
    Return
  ${EndIf}
  ; A folder of our own inside the one picked, never loose files among someone's things.
  StrLen $1 "\${PRODUCT}"
  StrCpy $1 $0 "" -$1
  ${If} $1 != "\${PRODUCT}"
    StrCpy $0 "$0\${PRODUCT}"
  ${EndIf}
  StrCpy $INSTDIR $0
  SendMessage $FolderLink ${WM_SETTEXT} 0 "STR:$INSTDIR"
FunctionEnd

Function DonePage
  !insertmacro Blank
  !insertmacro Line "${WORD_INSTALLED}" $TitleFont ${COLOUR_INK} title
  !insertmacro Buttons "${WORD_OPEN}" "${WORD_CLOSE}"
  nsDialogs::Show
FunctionEnd

Function StartScute
  ; A new shell starts in the person's folder, not in the program's.
  SetOutPath $PROFILE
  Exec '"$INSTDIR\${PROGRAM}"'
FunctionEnd

; ---- The uninstaller's page.

Function un.StartPage
  !insertmacro Blank
  !insertmacro Line "${WORD_REMOVE_TITLE}" $TitleFont ${COLOUR_INK} title
  nsis_tauri_utils::FindProcess "${PROGRAM}"
  Pop $0
  ${If} $0 = 0
    !insertmacro Line "${WORD_REMOVE_OPEN}" $TextFont ${COLOUR_DIM} note
  ${EndIf}
  ; A check mark of Windows' own keeps Windows' black for its words: they are a label of ours beside it.
  ${NSD_CreateCheckbox} 0 0 0 0 "${WORD_REMOVE_SETTINGS}"
  Pop $SettingsCheck
  !insertmacro Dress $SettingsCheck $TextFont ${COLOUR_INK}
  !insertmacro At_check $SettingsCheck
  !insertmacro Line "${WORD_REMOVE_SETTINGS}" $TextFont ${COLOUR_INK} check_label
  ${NSD_OnClick} $0 un.ToggleSettings
  !insertmacro Buttons "${WORD_REMOVE}" "${WORD_CANCEL}"
  nsDialogs::Show
FunctionEnd

Function un.ToggleSettings
  Pop $0
  SendMessage $SettingsCheck ${BM_CLICK} 0 0
FunctionEnd

Function un.ReadChoice
  ${NSD_GetState} $SettingsCheck $DeleteSettings
FunctionEnd

; ---- The work.

!macro Here
  SetShellVarContext current
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
!macroend

Function .onInit
  !insertmacro Here
  ${If} $INSTDIR == ""
    ReadRegStr $INSTDIR HKCU "${PRODUCTKEY}" ""
  ${EndIf}
  ${If} $INSTDIR == ""
    StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCT}"
  ${EndIf}
  StrCpy $Found "*"
  ReadRegStr $0 HKCU "${UNINSTKEY}" "DisplayVersion"
  ${If} $0 != ""
    nsis_tauri_utils::SemverCompare "${VERSION}" $0
    Pop $Found
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro Here
FunctionEnd

; An open Scute keeps running from its old file, which Windows lets us rename but not replace: an update closes
; nobody's terminal. The next setup or the uninstaller takes away an old file still in use now.
!macro SetAside file
  Delete "$INSTDIR\${file}.*.old"
  Rename "$INSTDIR\${file}" "$INSTDIR\${file}.$Aside.old"
!macroend

!macro PutBack file
  ${If} ${FileExists} "$INSTDIR\${file}.$Aside.old"
    Delete "$INSTDIR\${file}"
    Rename "$INSTDIR\${file}.$Aside.old" "$INSTDIR\${file}"
  ${EndIf}
!macroend

; The right click on a folder, or in one. The dot keeps the quote after a drive's own backslash (C:\) a quote.
!macro FolderMenu of
  WriteRegStr HKCU "Software\Classes\${of}\shell\${PRODUCT}" "" "${WORD_OPEN_FOLDER}"
  WriteRegStr HKCU "Software\Classes\${of}\shell\${PRODUCT}" "Icon" "$\"$INSTDIR\${PROGRAM}$\""
  WriteRegStr HKCU "Software\Classes\${of}\shell\${PRODUCT}\command" "" "$\"$INSTDIR\${PROGRAM}$\" $\"%V\.$\""
!macroend

Section
  SetDetailsPrint none
  SetOutPath $INSTDIR
  System::Call 'kernel32::GetTickCount()i.r0'
  StrCpy $Aside $0
  !insertmacro SetAside "${PROGRAM}"
  {{#each binaries}}
  !insertmacro SetAside "{{this}}"
  {{/each}}
  {{#each resources}}
  !insertmacro SetAside "{{this}}"
  {{/each}}
  ClearErrors
  File "/oname=${PROGRAM}" "{{main_binary_path}}"
  {{#each binaries}}
  File "/oname={{this}}" "{{@key}}"
  {{/each}}
  {{#each resources}}
  File "/oname={{this}}" "{{@key}}"
  {{/each}}
  ${If} ${Errors}
    Abort
  ${EndIf}
  Delete "$INSTDIR\${PROGRAM}.*.old"
  {{#each binaries}}
  Delete "$INSTDIR\\{{this}}.*.old"
  {{/each}}
  {{#each resources}}
  Delete "$INSTDIR\\{{this}}.*.old"
  {{/each}}
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${PRODUCTKEY}" "" $INSTDIR
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${PROGRAM}$\""
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "{{manufacturer}}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" "$\"$INSTDIR\uninstall.exe$\" /S"
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" "1"
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" "1"
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" "{{estimated_size}}"

  !insertmacro FolderMenu "Directory"
  !insertmacro FolderMenu "Directory\Background"

  ; A shortcut starts its program in the folder that is current when it is made.
  SetOutPath $PROFILE
  CreateDirectory "$SMPROGRAMS\${PRODUCT}"
  CreateShortcut "$SMPROGRAMS\${PRODUCT}\${PRODUCT}.lnk" "$INSTDIR\${PROGRAM}"
  ApplicationID::Set "$SMPROGRAMS\${PRODUCT}\${PRODUCT}.lnk" "{{identifier}}"
SectionEnd

Function .onInstFailed
  ${If} $Aside != ""
    !insertmacro PutBack "${PROGRAM}"
    {{#each binaries}}
    !insertmacro PutBack "{{this}}"
    {{/each}}
    {{#each resources}}
    !insertmacro PutBack "{{this}}"
    {{/each}}
  ${EndIf}
  ${IfNot} ${Silent}
    SendMessage $WorkingLine ${WM_SETTEXT} 0 "STR:${WORD_FAILED}"
    !insertmacro Button 2 "${WORD_CLOSE}"
  ${EndIf}
FunctionEnd

; What this setup or an earlier one put there and nothing else: the person's settings stay unless they said otherwise.
Section Uninstall
  SetDetailsPrint none
  Delete "$INSTDIR\${PROGRAM}"
  ${If} ${FileExists} "$INSTDIR\${PROGRAM}"
    nsis_tauri_utils::KillProcess "${PROGRAM}"
    Pop $0
    Sleep 500
    Delete "$INSTDIR\${PROGRAM}"
  ${EndIf}
  Delete "$INSTDIR\${PROGRAM}.*.old"
  {{#each binaries}}
  Delete "$INSTDIR\\{{this}}"
  Delete "$INSTDIR\\{{this}}.*.old"
  {{/each}}
  {{#each resources}}
  Delete "$INSTDIR\\{{this}}"
  Delete "$INSTDIR\\{{this}}.*.old"
  {{/each}}
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${PRODUCT}\${PRODUCT}.lnk"
  RMDir "$SMPROGRAMS\${PRODUCT}"
  ; The setups up to 1.1.0 offered one on the desktop.
  Delete "$DESKTOP\${PRODUCT}.lnk"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\${PRODUCT}"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\${PRODUCT}"
  DeleteRegKey HKCU "${UNINSTKEY}"
  ${If} $DeleteSettings = 1
    DeleteRegKey HKCU "${PRODUCTKEY}"
    {{#each appdata_paths}}
    RMDir /r "{{unescape_dollar_sign this}}"
    {{/each}}
  ${EndIf}
SectionEnd
