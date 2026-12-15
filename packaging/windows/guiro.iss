; Batch 31: the Windows installer (Inno Setup 6). For one user and without
; administrator rights: guiro drives that user's applications, and the access
; token is theirs.
;
;   ISCC /DVersion=0.3.0 /DArch=x86_64 /DStage=<folder with guiro.exe> guiro.iss

#ifndef Version
  #error Version is not defined
#endif
#ifndef Arch
  #error Arch is not defined
#endif
#ifndef Stage
  #error Stage is not defined
#endif

[Setup]
AppId={{6E0C2D0B-6F0B-4C57-9B3B-8A8D0B5E7C31}
AppName=guiro
AppVersion={#Version}
AppVerName=guiro {#Version}
AppPublisher=autoguiro
AppPublisherURL=https://github.com/autoguiro/guiro
VersionInfoVersion={#Version}
DefaultDirName={autopf}\guiro
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
MinVersion=10.0
ChangesEnvironment=yes
LicenseFile={#Stage}\LICENSE
UninstallDisplayIcon={app}\guiro.exe
OutputBaseFilename=guiro-{#Version}-windows-{#Arch}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Files]
Source: "{#Stage}\guiro.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\THIRD-PARTY.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Run]
; The config with a new access token; one that is there stays as it is.
Filename: "{app}\guiro.exe"; Parameters: "config init"; Flags: runhidden

[Code]
const
  EnvironmentKey = 'Environment';

function Folders: String;
begin
  if not RegQueryStringValue(HKCU, EnvironmentKey, 'Path', Result) then
    Result := '';
end;

{ `guiro` in a new terminal: the folder goes to the end of the user's Path. }
procedure AddToPath;
var
  Path: String;
begin
  Path := Folders;
  if Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', ';' + Uppercase(Path) + ';') > 0 then
    exit;
  if (Path <> '') and (Path[Length(Path)] <> ';') then
    Path := Path + ';';
  RegWriteExpandStringValue(HKCU, EnvironmentKey, 'Path', Path + ExpandConstant('{app}'));
end;

procedure RemoveFromPath;
var
  Path: String;
  At: Integer;
begin
  Path := ';' + Folders + ';';
  At := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', Uppercase(Path));
  if At = 0 then
    exit;
  Delete(Path, At, Length(ExpandConstant('{app}')) + 1);
  { The two that were added around it. }
  Path := Copy(Path, 2, Length(Path) - 2);
  RegWriteExpandStringValue(HKCU, EnvironmentKey, 'Path', Path);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    AddToPath;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath;
end;
