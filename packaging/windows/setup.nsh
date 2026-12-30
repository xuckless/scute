; Written by scripts/brand.py from packaging/installers.json; change it there.
!define ART "${__FILEDIR__}"
!define COLOUR_GROUND "1A1B26"
!define COLOUR_INK "C0CAF5"
!define COLOUR_DIM "8C95BF"
!define COLOUR_LINK "7AA2F7"
!define COLOUR_BAR "7AA2F7"
!define COLOUR_TRACK "2C2F45"
!define WORD_WINDOW "Scute"
!define WORD_FOLDER_LABEL "Folder"
!define WORD_FOLDER_PICK "Folder for Scute"
!define WORD_CANCEL "Cancel"
!define WORD_CLOSE "Close"
!define WORD_INSTALLING "Installing Scute ${VERSION}"
!define WORD_INSTALLED "Scute ${VERSION} is installed"
!define WORD_OPEN "Start Scute"
!define WORD_OPEN_FOLDER "Open in Scute"
!define WORD_FAILED "Scute was not installed"
!define WORD_REMOVE_TITLE "Remove Scute ${VERSION}"
!define WORD_REMOVE "Remove"
!define WORD_REMOVE_OPEN "Scute is open and will close."
!define WORD_REMOVE_SETTINGS "Delete my settings too"
!define WORD_REMOVING "Removing Scute"
!define WINDOW_WIDE 560
!define WINDOW_HIGH 340
!define FONT_TITLE "Geist Plus SemiBold"
!define FONT_TITLE_POINTS 17
!define FONT_TITLE_FILE "GeistPlus-SemiBold.ttf"
!define FONT_TEXT "Geist Plus"
!define FONT_TEXT_POINTS 10
!define FONT_TEXT_FILE "GeistPlus-Regular.ttf"
!macro At_page window
  !insertmacro Place ${window} 232 80 296 160
!macroend
!macro At_go window
  !insertmacro Place ${window} 232 260 128 32
!macroend
!macro At_leave window
  !insertmacro Place ${window} 368 260 88 32
!macroend
!macro At_title window
  !insertmacro Place ${window} 0 0 296 34
!macroend
!macro At_folder_label window
  !insertmacro Place ${window} 0 48 296 20
!macroend
!macro At_folder window
  !insertmacro Place ${window} 0 70 296 20
!macroend
!macro At_bar window
  !insertmacro Place ${window} 0 56 296 4
!macroend
!macro At_note window
  !insertmacro Place ${window} 0 48 296 20
!macroend
!macro At_check window
  !insertmacro Place ${window} 0 80 18 20
!macroend
!macro At_check_label window
  !insertmacro Place ${window} 24 80 272 20
!macroend
; What the first page says and does, by how this version compares with the one here (* when none is).
!macro StartWords found title go
  ${Select} ${found}
    ${Case} "1"
      StrCpy ${title} "Update Scute to ${VERSION}"
      StrCpy ${go} "Update"
    ${Case} "0"
      StrCpy ${title} "Install Scute ${VERSION} again"
      StrCpy ${go} "Install"
    ${Case} "-1"
      StrCpy ${title} "Go back to Scute ${VERSION}"
      StrCpy ${go} "Go back"
    ${CaseElse}
      StrCpy ${title} "Install Scute ${VERSION}"
      StrCpy ${go} "Install"
  ${EndSelect}
!macroend
; The side picture drawn for this display's scale, or the next one below.
!macro SidePicture
  ${If} $Dpi >= 288
    File "/oname=$PLUGINSDIR\side.bmp" "${ART}\side-300.bmp"
  ${ElseIf} $Dpi >= 240
    File "/oname=$PLUGINSDIR\side.bmp" "${ART}\side-250.bmp"
  ${ElseIf} $Dpi >= 192
    File "/oname=$PLUGINSDIR\side.bmp" "${ART}\side-200.bmp"
  ${ElseIf} $Dpi >= 168
    File "/oname=$PLUGINSDIR\side.bmp" "${ART}\side-175.bmp"
  ${ElseIf} $Dpi >= 144
    File "/oname=$PLUGINSDIR\side.bmp" "${ART}\side-150.bmp"
  ${ElseIf} $Dpi >= 120
    File "/oname=$PLUGINSDIR\side.bmp" "${ART}\side-125.bmp"
  ${Else}
    File "/oname=$PLUGINSDIR\side.bmp" "${ART}\side-100.bmp"
  ${EndIf}
!macroend
