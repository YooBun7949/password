; 安装/卸载自定义行为
; 1) 安装完成后把安装目录记到 %APPDATA%\com.password.vault\install-dir，
;    应用写自启项时以此为唯一权威路径，保证注册表指向的是安装后的主程序，
;    安装包自身永远不会被写成自启项。
; 2) 安装最后一步提供「开机自动启动」勾选项（默认不勾），勾选时只写一个标记文件，
;    真正的自启注册表项由应用在首次启动时写入。
; 3) 卸载时清掉自启项与两个标记，避免残留开机启动。

!include "nsDialogs.nsh"

Var AutoStartCheckbox
Var AutoStartState

!macro NSIS_HOOK_PREFINISHPAGE
  Page custom AutoStartPageCreate AutoStartPageLeave
!macroend

Function AutoStartPageCreate
  !insertmacro MUI_HEADER_TEXT "启动选项" "是否随 Windows 自动启动"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateCheckbox} 0 24u 100% 12u "开机自动启动（仅当前用户，之后可在应用设置中修改）"
  Pop $AutoStartCheckbox
  ${NSD_SetState} $AutoStartCheckbox ${BST_UNCHECKED}
  nsDialogs::Show
FunctionEnd

Function AutoStartPageLeave
  ${NSD_GetState} $AutoStartCheckbox $AutoStartState
  ${If} $AutoStartState == ${BST_CHECKED}
    CreateDirectory "$APPDATA\com.password.vault"
    FileOpen $0 "$APPDATA\com.password.vault\autostart-on-first-run" w
    FileWrite $0 "1"
    FileClose $0
  ${EndIf}
FunctionEnd

!macro NSIS_HOOK_POSTINSTALL
  ; 只记录安装目录，不写 Run：自启项的写入与校验统一由应用负责
  CreateDirectory "$APPDATA\com.password.vault"
  FileOpen $0 "$APPDATA\com.password.vault\install-dir" w
  FileWrite $0 "$INSTDIR"
  FileClose $0
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; 自启项的值名取产品名「密码库」，这里同时清掉旧名称与任务管理器的启用记录
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "密码库"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "密码库"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "password-vault"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "password-vault"
  Delete "$APPDATA\com.password.vault\autostart-on-first-run"
  Delete "$APPDATA\com.password.vault\install-dir"
!macroend
