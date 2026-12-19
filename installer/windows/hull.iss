; Inno Setup script for Hull's installer (hull-windows-x64-setup.exe). The release workflow compiles it:
;
;   ISCC.exe /DAppVersion=1.0.0 /DSourceDir=<folder with hull.exe, hull.com and JetBrainsMono-LICENSE> /DOutputDir=<folder> hull.iss
;
; It installs for the current user, with no administrator rights, into %LOCALAPPDATA%\Programs\Hull. It adds a Start
; menu entry, `hull` on PATH, starting at sign-in if asked, and an uninstall entry. A Hull that runs is stopped first,
; so Windows has its taskbar while files change.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\dist\hull"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
; Never change AppId: Windows uses it to find an installed Hull to upgrade.
AppId={{F26EF57E-FAF4-4658-A169-3370183CFA95}
AppName=Hull
AppVersion={#AppVersion}
AppVerName=Hull {#AppVersion}
AppPublisher=vyeos
AppPublisherURL=https://github.com/vyeos/hull
AppSupportURL=https://github.com/vyeos/hull/issues
AppUpdatesURL=https://github.com/vyeos/hull/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\Hull
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 11.
MinVersion=10.0.22000
ChangesEnvironment=yes
; Hull is asked to stop in PrepareToInstall.
CloseApplications=no
RestartApplications=no
OutputDir={#OutputDir}
OutputBaseFilename=hull-windows-x64-setup
SetupIconFile=..\..\assets\hull.ico
LicenseFile=..\..\LICENSE
UninstallDisplayIcon={app}\hull.exe
UninstallDisplayName=Hull
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Messages]
FinishedLabel=Setup has installed [name] on your computer.%n%nWhen Hull starts, it takes the place of the Windows taskbar. To leave it: press Win, type "quit", and choose Quit Hull. Windows gets everything back.

[Tasks]
Name: signin; Description: "Start Hull when I sign in"; Flags: unchecked

[Files]
Source: "{#SourceDir}\hull.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\hull.com"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\JetBrainsMono-LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Hull"; Filename: "{app}\hull.exe"; Comment: "Start Hull, or open its settings when it runs"

[Registry]
; The same value Settings > System > Start when I sign in writes.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Hull"; ValueData: """{app}\hull.exe"""; Tasks: signin
; `hull` in any new terminal.
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\hull.exe"; Description: "Start Hull"; Flags: nowait postinstall skipifsilent
; Updated silently while it ran: it runs again.
Filename: "{app}\hull.exe"; Flags: nowait; Check: StartAgain

[Code]
var
  WasRunning: Boolean;

function StartAgain: Boolean;
begin
  Result := WasRunning and WizardSilent;
end;

function NeedsAddPath(Dir: String): Boolean;
var
  Path: String;
begin
  // Hull updating itself: whether it is on PATH is a setting of its own, and stays as it is.
  if ExpandConstant('{param:KEEPPATH|0}') = '1' then begin
    Result := False;
    exit;
  end;
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Path) then begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';') = 0;
end;

// Asks the Hull in this folder to stop and waits until its files are free: whether they are.
function StopHull(Dir: String): Boolean;
var
  Code, I: Integer;
  Exe: String;
begin
  Result := True;
  Exe := Dir + '\hull.exe';
  if not FileExists(Exe) then exit;
  Exec(Dir + '\hull.com', 'stop', Dir, SW_HIDE, ewWaitUntilTerminated, Code);
  for I := 1 to 40 do begin
    // A program that runs can be renamed but not opened for writing.
    if FileCopy(Exe, Exe + '.tmp', False) and DeleteFile(Exe) then begin
      RenameFile(Exe + '.tmp', Exe);
      exit;
    end;
    DeleteFile(Exe + '.tmp');
    Sleep(250);
  end;
  Result := False;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  WasRunning := FindWindowByClassName('HullTaskbar') <> 0;
  if not StopHull(ExpandConstant('{app}')) then
    Result := 'Hull is still running. Quit it (press Win, type "quit"), then try again.';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Path, Dir, Run: String;
  P, Code: Integer;
begin
  Dir := ExpandConstant('{app}');
  if CurUninstallStep = usUninstall then begin
    StopHull(Dir);
    // Whatever a Hull that crashed left hidden.
    Exec(Dir + '\hull.exe', '--restore', Dir, SW_HIDE, ewWaitUntilTerminated, Code);
    if RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Hull', Run) then
      if Pos(Uppercase(Dir), Uppercase(Run)) > 0 then
        RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Hull');
  end;
  if CurUninstallStep <> usPostUninstall then exit;
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Path) then exit;
  Path := ';' + Path + ';';
  P := Pos(';' + Uppercase(Dir) + ';', Uppercase(Path));
  if P = 0 then exit;
  Delete(Path, P, Length(Dir) + 1);
  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Copy(Path, 2, Length(Path) - 2));
end;
