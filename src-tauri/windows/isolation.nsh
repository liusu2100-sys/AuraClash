; 卸载 AuraClash 时一起卸掉隔离服务（会先恢复普通网络）。升级时不卸
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
  ${AndIf} ${FileExists} "$PROGRAMFILES64\AuraClash Isolation\aura-isolation.exe"
    ExecShellWait "runas" "$INSTDIR\aura-isolation.exe" "uninstall" SW_HIDE
  ${EndIf}
!macroend
