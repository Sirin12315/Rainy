; Rainy 安装程序（NSIS 3，简体中文，按用户安装、不需要管理员权限）
; 编译示例：
;   makensis /DAPP_EXE=E:\Rust\target\release\rainy-app.exe /DOUTFILE=Rainy-Setup-0.1.0.exe installer\Rainy.nsi
Unicode true
!include "MUI2.nsh"

!define APP_NAME "Rainy"
!define APP_VER "0.1.0"
!define APP_PUBLISHER "Sirin"
!define APP_URL "https://github.com/Sirin12315/Rainy"
!ifndef APP_EXE
  !error "请用 /DAPP_EXE=<rainy-app.exe 路径> 指定要打包的程序"
!endif
!ifndef OUTFILE
  !define OUTFILE "Rainy-Setup-${APP_VER}.exe"
!endif
!define ROOT "${__FILEDIR__}\.."

Name "${APP_NAME} ${APP_VER}"
OutFile "${OUTFILE}"
SetCompressor /SOLID lzma
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "Software\${APP_NAME}" "InstallDir"
RequestExecutionLevel user
ShowInstDetails show
ShowUninstDetails show

VIProductVersion "${APP_VER}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "Rainy 现代战舰涂装与音频工坊 安装程序"
VIAddVersionKey "FileVersion" "${APP_VER}"
VIAddVersionKey "ProductVersion" "${APP_VER}"
VIAddVersionKey "CompanyName" "${APP_PUBLISHER}"
VIAddVersionKey "LegalCopyright" "GPL-3.0 · ${APP_URL}"
VIAddVersionKey "OriginalFilename" "Rainy-Setup-${APP_VER}.exe"

!define MUI_ICON "${ROOT}\crates\rainy-app\icons\icon.ico"
!define MUI_UNICON "${ROOT}\crates\rainy-app\icons\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\Rainy.exe"
!define MUI_FINISHPAGE_RUN_TEXT "立即运行 Rainy"
!define MUI_FINISHPAGE_LINK "项目主页（源码 / 更新日志）"
!define MUI_FINISHPAGE_LINK_LOCATION "${APP_URL}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Section "Rainy" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"
  File /oname=Rainy.exe "${APP_EXE}"
  ; GPL-3.0 与内嵌 PhotoCraft 的许可/署名文件
  SetOutPath "$INSTDIR\licenses"
  File "${ROOT}\LICENSE"
  File "${ROOT}\crates\rainy-app\photocraft\LICENSE-MIT"
  File "${ROOT}\crates\rainy-app\photocraft\LICENSE-APACHE"
  File "${ROOT}\crates\rainy-app\photocraft\NOTICE"
  File "${ROOT}\crates\rainy-app\photocraft\ATTRIBUTION.md"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\Rainy.exe" "" "$INSTDIR\Rainy.exe" 0
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk" "$INSTDIR\Uninstall.exe"
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\Rainy.exe" "" "$INSTDIR\Rainy.exe" 0

  WriteRegStr HKCU "Software\${APP_NAME}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "DisplayName" "${APP_NAME} · 现代战舰涂装与音频工坊"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "DisplayVersion" "${APP_VER}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "DisplayIcon" "$INSTDIR\Rainy.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "URLInfoAbout" "${APP_URL}"
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  ; 只删装进来的文件；$INSTDIR 里的配置、备份（_mw_* 等用户数据）留着不动
  Delete "$INSTDIR\Rainy.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir /r "$INSTDIR\licenses"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
  DeleteRegKey HKCU "Software\${APP_NAME}"
SectionEnd
