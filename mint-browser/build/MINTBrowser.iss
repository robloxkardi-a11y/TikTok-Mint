#define AppName "MINT Browser"
#define AppVersion "1.4.0"

[Setup]
AppId={{9A6E5B5D-39B2-4F29-9B70-E13E1BC5D8F4}}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=MINT Browser Project
DefaultDirName={localappdata}\Programs\MINT Browser
DefaultGroupName=MINT Browser
OutputDir=..\dist
OutputBaseFilename=MINTBrowser-Setup-x64
UninstallDisplayIcon={app}\MINTBrowser.exe
SetupIconFile=..\assets\mint-browser.ico
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
ArchitecturesInstallIn64BitMode=x64
DisableProgramGroupPage=yes
CloseApplications=yes
RestartApplications=no

[Files]
Source: "..\dist\payload\MINTBrowser.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\mint-browser.ico"; DestDir: "{app}\assets"; Flags: ignoreversion
Source: "..\dist\payload\chrome\*"; DestDir: "{app}\chrome"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\dist\payload\extension\*"; DestDir: "{app}\extension"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\dist\payload\theme-mint\*"; DestDir: "{app}\theme-mint"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\dist\payload\ubol\*"; DestDir: "{app}\ubol"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\dist\payload\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\dist\payload\Update-Chromium.ps1"; DestDir: "{app}\tools"; Flags: ignoreversion
Source: "..\dist\payload\open-chrome-migration.ps1"; DestDir: "{app}\tools"; Flags: ignoreversion
Source: "..\dist\payload\migrate-chrome-profile.ps1"; DestDir: "{app}\tools"; Flags: ignoreversion
Source: "..\dist\payload\chromium-version.txt"; DestDir: "{app}\tools"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"; GroupDescription: "Дополнительно:"; Flags: unchecked

[Icons]
Name: "{autoprograms}\MINT Browser"; Filename: "{app}\MINTBrowser.exe"; IconFilename: "{app}\assets\mint-browser.ico"
Name: "{autoprograms}\Перенос профиля Chrome в MINT"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\tools\migrate-chrome-profile.ps1"""
Name: "{autodesktop}\MINT Browser"; Filename: "{app}\MINTBrowser.exe"; IconFilename: "{app}\assets\mint-browser.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\MINTBrowser.exe"; Description: "Запустить MINT Browser"; Flags: postinstall nowait skipifsilent
