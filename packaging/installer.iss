; Installs for the current user, without administrator rights. The user's
; data in %LOCALAPPDATA%\Photon Harbor is never touched, not even on removal.
#ifndef AppVersion
  #error Give the version: ISCC /DAppVersion=1.2.3 installer.iss
#endif

[Setup]
AppId={{6C1B0E5B-6C1D-4E0A-9B8D-2F3B7C0F51A7}
AppName=Photon Harbor
AppVersion={#AppVersion}
AppPublisher=Photon Harbor contributors
AppPublisherURL=https://github.com/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop
DefaultDirName={autopf}\Photon Harbor
DefaultGroupName=Photon Harbor
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\LICENSE
SetupIconFile=..\crates\desktop-ui\assets\icon.ico
UninstallDisplayIcon={app}\photon-harbor.exe
OutputDir=..\dist
OutputBaseFilename=photon-harbor-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\photon-harbor.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Photon Harbor"; Filename: "{app}\photon-harbor.exe"
Name: "{autodesktop}\Photon Harbor"; Filename: "{app}\photon-harbor.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\photon-harbor.exe"; Description: "{cm:LaunchProgram,Photon Harbor}"; Flags: nowait postinstall skipifsilent

[Registry]
; Written by the application when the user turns on "Start with the system".
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "Photon Harbor"; Flags: uninsdeletevalue dontcreatekey
