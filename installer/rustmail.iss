; RustMail Windows 安装脚本（Inno Setup 6）
; 编译：scripts\build-installer.ps1（会自动定位 ISCC.exe）
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#define AppName "RustMail"
#define AppPublisher "Ahjol-XDN"
#define AppURL "https://github.com/Ahjol-XDN/rustmail"
#define AppExeName "rustmail-gui.exe"

[Setup]
AppId={{B2D6DF3F-0D00-43CA-9DC2-27A009643317}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
AppCopyright=MIT License
DefaultDirName={autopf}\RustMail
DefaultGroupName=RustMail
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=RustMail-{#AppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName} {#AppVersion}
MinVersion=10.0
UsePreviousAppDir=yes
SetupLogging=yes
CloseApplications=yes
CloseApplicationsFilter=*.exe
ChangesAssociations=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式(D)"; GroupDescription: "附加任务:"; Flags: unchecked

[Files]
Source: "..\target\release\rustmail.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\rustmail-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\rustmail-mcp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\config.example.toml"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\RustMail"; Filename: "{app}\{#AppExeName}"
Name: "{group}\RustMail（演示模式）"; Filename: "{app}\{#AppExeName}"; Parameters: "--demo"
Name: "{group}\使用说明 (README)"; Filename: "{app}\README.md"
Name: "{group}\命令行与 MCP 用法"; Filename: "{app}\README.md"
Name: "{group}\卸载 RustMail"; Filename: "{uninstallexe}"
Name: "{autodesktop}\RustMail"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "立即启动 RustMail"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{cmd}"; Parameters: "/c taskkill /IM rustmail-gui.exe /F"; Flags: runhidden; RunOnceId: "CloseRustMail"
