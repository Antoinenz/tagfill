; Tagfill installer for Windows (Inno Setup 6).
; Installs for the current user only, so neither installing nor the built-in
; updater (which runs this silently) needs an administrator prompt.
; Build: iscc /DAppVersion=0.3.0 packaging\windows\tagfill.iss

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#define Root "..\.."

[Setup]
AppId={{F12DB3FD-1FE9-429A-8ADE-0275D153BF44}
AppName=Tagfill
AppVersion={#AppVersion}
AppVerName=Tagfill {#AppVersion}
AppPublisher=Antoine Rossi
AppPublisherURL=https://github.com/Antoinenz/tagfill
AppUpdatesURL=https://github.com/Antoinenz/tagfill/releases
DefaultDirName={localappdata}\Programs\Tagfill
DisableDirPage=auto
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#Root}\dist
OutputBaseFilename=tagfill-setup-windows-x86_64
SetupIconFile={#Root}\assets\icon.ico
UninstallDisplayIcon={app}\tagfill.exe
UninstallDisplayName=Tagfill
LicenseFile={#Root}\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Root}\target\release\tagfill.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Tagfill"; Filename: "{app}\tagfill.exe"
Name: "{autodesktop}\Tagfill"; Filename: "{app}\tagfill.exe"; Tasks: desktopicon

[Run]
; Also runs after a silent install, which is how the updater restarts the app.
Filename: "{app}\tagfill.exe"; Description: "{cm:LaunchProgram,Tagfill}"; Flags: nowait postinstall
