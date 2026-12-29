; Installs for the current user, without administrator rights. The user's
; data in %LOCALAPPDATA%\GPhotosUnlimitedDesktop is never touched, not even on removal.
#ifndef AppVersion
  #error Give the version: ISCC /DAppVersion=1.2.3 installer.iss
#endif

[Setup]
AppId={{6C1B0E5B-6C1D-4E0A-9B8D-2F3B7C0F51A7}
AppName=GPhotosUnlimitedDesktop
AppVersion={#AppVersion}
AppPublisher=GPhotosUnlimitedDesktop contributors
AppPublisherURL=https://github.com/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop
DefaultDirName={autopf}\GPhotosUnlimitedDesktop
DefaultGroupName=GPhotosUnlimitedDesktop
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\LICENSE
SetupIconFile=..\crates\desktop-ui\assets\icon.ico
UninstallDisplayIcon={app}\GPhotosUnlimitedDesktop.exe
OutputDir=..\dist
OutputBaseFilename=GPhotosUnlimitedDesktop-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\GPhotosUnlimitedDesktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\GPhotosUnlimitedDesktop"; Filename: "{app}\GPhotosUnlimitedDesktop.exe"
Name: "{autodesktop}\GPhotosUnlimitedDesktop"; Filename: "{app}\GPhotosUnlimitedDesktop.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\GPhotosUnlimitedDesktop.exe"; Description: "{cm:LaunchProgram,GPhotosUnlimitedDesktop}"; Flags: nowait postinstall skipifsilent
; An update started by the program opens it again.
Filename: "{app}\GPhotosUnlimitedDesktop.exe"; Parameters: "--updated"; Flags: nowait; Check: IsUpdate

[Registry]
; Written by the application when the user turns on "Start with the system".
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "GPhotosUnlimitedDesktop"; Flags: uninsdeletevalue dontcreatekey

[Code]
{ The program gives /UPDATE=1 when it updates itself. }
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

{ Windows keeps the file of a running program from being written. }
function IsRunning(Program_: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if FileExists(Program_) then
    try
      Stream := TFileStream.Create(Program_, fmOpenReadWrite or fmShareExclusive);
      Stream.Free;
    except
      Result := True;
    end;
end;

{ The program that started the update finishes its work before it ends. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Tries: Integer;
begin
  Result := '';
  Tries := 0;
  while IsUpdate and IsRunning(ExpandConstant('{app}\GPhotosUnlimitedDesktop.exe')) and (Tries < 240) do
  begin
    Sleep(250);
    Tries := Tries + 1;
  end;
end;
