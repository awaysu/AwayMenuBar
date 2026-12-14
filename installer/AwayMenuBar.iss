; AwayMenuBar installer (Inno Setup 6).
; Built by scripts/package-windows.ps1, which passes the version and folders:
;   ISCC /DMyAppVersion=1.0.3 /DMyFileVersion=1.0.3.0 /DSourceDir=<staged files> /DOutputDir=<dist> AwayMenuBar.iss
; Per-user install (no administrator rights, no UAC): {localappdata}\Programs\AwayMenuBar.
; Uninstalling never deletes the settings (%AppData%\AwayMenuBar\config.json).

#ifndef MyAppVersion
  #error Pass /DMyAppVersion=<version> (scripts/package-windows.ps1 does)
#endif
#ifndef MyFileVersion
  #define MyFileVersion "0.0.0.0"
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<folder with the staged files>
#endif
#ifndef OutputDir
  #define OutputDir "Output"
#endif

#define MyAppName "AwayMenuBar"
#define MyAppPublisher "Awaysu"
#define MyAppURL "https://www.awaysu.cc/software/awaymenubar"
#define MyAppExeName "AwayMenuBar.exe"

[Setup]
AppId={{8E3F1B74-2C5A-4D09-B6E1-7A4C9D2F5B31}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppCopyright=Copyright (c) 2026 Chih-Wei Su (Awaysu)
VersionInfoVersion={#MyFileVersion}
VersionInfoProductName={#MyAppName}
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription={#MyAppName} Setup
DefaultDirName={autopf}\AwayMenuBar
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir={#OutputDir}
OutputBaseFilename=AwayMenuBar-Setup-v{#MyAppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName} {#MyAppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; The bar is normally running: let Setup close it before replacing the exe, and
; start it again afterwards (the [Run] entry below).
CloseApplications=yes
RestartApplications=no

[Languages]
; Chinese: the official Inno Setup translation, kept here with a UTF-8 BOM so ISCC reads
; it as UTF-8 whatever the build machine's code page.
Name: "chinesetraditional"; MessagesFile: "ChineseTraditional.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
; "Start with Windows" is switched on from inside the program; remove it on uninstall.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "AwayMenuBar"; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Stop the running bar so its exe can be removed.
Filename: "{sys}\taskkill.exe"; Parameters: "/IM {#MyAppExeName} /F"; Flags: runhidden; RunOnceId: "StopAwayMenuBar"
