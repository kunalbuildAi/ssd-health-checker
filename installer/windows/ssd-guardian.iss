; Inno Setup 6 installer script for SSD Guardian (Desktop + Single Background Service)
#define MyAppName "SSD Guardian"
#define MyAppVersion "0.1.0"
#define MyAppPublisher "kunalbuildAi"
#define MyAppURL "https://github.com/kunalbuildAi/ssd-health-checker"
#define ServiceName "SsdGuardianMonitor"

[Setup]
AppId={{8E3C6C14-4C9B-4A2B-B4E5-2B213A94D710}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
DefaultDirName={autopf}\SSD Guardian
DefaultGroupName={#MyAppName}
PrivilegesRequired=admin
OutputDir=..\..\dist-release
OutputBaseFilename=SSDGuardianSetup-{#MyAppVersion}
SetupIconFile=..\..\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\ssd-guardian-desktop.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "..\..\target\release\ssd-guardian-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\ssd-guardian-service.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\ssd-guardian-server.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\scripts\windows\install-service.ps1"; DestDir: "{app}\scripts"; Flags: ignoreversion
Source: "..\..\scripts\windows\uninstall-service.ps1"; DestDir: "{app}\scripts"; Flags: ignoreversion
Source: "..\..\scripts\windows\upgrade-preserve-db.ps1"; DestDir: "{app}\scripts"; Flags: ignoreversion

[Dirs]
; Persistent SQLite WAL data lives in ProgramData so upgrades preserve history automatically
Name: "{commonappdata}\SSDGuardian"

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\ssd-guardian-desktop.exe"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\ssd-guardian-desktop.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"
Name: "autostartui"; Description: "Launch SSD Guardian tray icon at sign-in"; GroupDescription: "Startup:"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "SSDGuardianUI"; ValueData: """{app}\ssd-guardian-desktop.exe"" --minimized"; Flags: uninsdeletevalue; Tasks: autostartui

[Run]
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\scripts\install-service.ps1"" -ServiceExe ""{app}\ssd-guardian-service.exe"" -DataDir ""{commonappdata}\SSDGuardian"""; Flags: runhidden waituntilterminated
Filename: "{app}\ssd-guardian-desktop.exe"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\scripts\uninstall-service.ps1"" -DataDir ""{commonappdata}\SSDGuardian"""; Flags: runhidden waituntilterminated
