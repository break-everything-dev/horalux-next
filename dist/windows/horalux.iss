; Inno Setup script for the Windows installer. Build it with
; scripts/build-windows-installer.ps1, which gives the version and the folder
; with everything to install.
;
; It installs for the current user, without administrator rights, and removes
; everything it put there again. Settings and styles stay on uninstall, unless
; the user says otherwise.

#ifndef Version
  #error Build this with scripts/build-windows-installer.ps1
#endif

[Setup]
AppId={{e3ca5a76-fc4e-44e2-bcab-0b9b8e155718}
AppName=Horalux
AppVersion={#Version}
AppPublisher=Horalux contributors
AppPublisherURL=https://github.com/break-everything-dev/horalux
AppSupportURL=https://github.com/break-everything-dev/horalux/issues
AppUpdatesURL=https://github.com/break-everything-dev/horalux/releases
DefaultDirName={autopf}\Horalux
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 1809: the sockets the programs talk through need 1803.
MinVersion=10.0.17763
OutputDir={#OutputDir}
OutputBaseFilename=horalux-{#Version}-windows-x64-setup
SetupIconFile=horalux.ico
UninstallDisplayIcon={app}\horalux-gui.exe
UninstallDisplayName=Horalux
VersionInfoVersion={#Version}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
ChangesEnvironment=yes
; Stopped by PrepareToInstall below, which lets it save first.
CloseApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autostart"; Description: "Start the clock when I log in"
Name: "path"; Description: "Make the ""horalux"" command available in terminals (adds a folder to PATH)"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Horalux"; Filename: "{app}\horalux-gui.exe"; Comment: "Settings for the on-screen clock"

[Run]
Filename: "{app}\horalux.exe"; Parameters: "autostart enable --no-start"; Flags: runhidden; Tasks: autostart
; An update with the box cleared.
Filename: "{app}\horalux.exe"; Parameters: "autostart disable"; Flags: runhidden; Tasks: not autostart
Filename: "{app}\horalux.exe"; Parameters: "start"; Flags: runhidden; Check: ClockWasRunning
Filename: "{app}\horalux-gui.exe"; Description: "Start the clock and open its settings"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\horalux.exe"; Parameters: "autostart disable"; Flags: runhidden; RunOnceId: "autostart"
Filename: "{app}\horalux.exe"; Parameters: "stop"; Flags: runhidden; RunOnceId: "stop"

[UninstallDelete]
; The clock's log, the settings window's size and page, and the socket's folder.
Type: filesandordirs; Name: "{localappdata}\horalux"

[Code]
var
  WasRunning: Boolean;

function ClockWasRunning: Boolean;
begin
  Result := WasRunning;
end;

{ Runs "horalux.exe ARGS" of an installed copy; whether it answered 0. }
function RunHoralux(Args: String): Boolean;
var
  Code: Integer;
begin
  Result := FileExists(ExpandConstant('{app}\horalux.exe'))
    and Exec(ExpandConstant('{app}\horalux.exe'), Args, '', SW_HIDE, ewWaitUntilTerminated, Code)
    and (Code = 0);
end;

{ An update: the running clock keeps its program file in use. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  WasRunning := RunHoralux('status');
  if WasRunning and not RunHoralux('stop') then
    Result := 'The clock is still running. Stop it with "horalux stop", then try again.';
end;

{ PATH of the current user, as a list between semicolons. }
function PathWithout(Path, Dir: String): String;
var
  P: Integer;
begin
  Path := ';' + Path + ';';
  P := Pos(';' + Uppercase(Dir) + ';', Uppercase(Path));
  while P > 0 do begin
    Delete(Path, P, Length(Dir) + 1);
    P := Pos(';' + Uppercase(Dir) + ';', Uppercase(Path));
  end;
  Result := Copy(Path, 2, Length(Path) - 2);
end;

procedure ChangePath(Add: Boolean);
var
  Before, After: String;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Before) then
    Before := '';
  After := PathWithout(Before, ExpandConstant('{app}'));
  { In front of a final semicolon, so that removing it leaves what was there. }
  if Add and (After = '') then
    After := ExpandConstant('{app}')
  else if Add and (After[Length(After)] = ';') then
    After := After + ExpandConstant('{app}') + ';'
  else if Add then
    After := After + ';' + ExpandConstant('{app}');
  if After <> Before then
    RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', After);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    ChangePath(WizardIsTaskSelected('path'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Settings: String;
begin
  if CurUninstallStep = usUninstall then
    ChangePath(False);
  Settings := ExpandConstant('{userappdata}\horalux');
  if (CurUninstallStep = usPostUninstall) and DirExists(Settings) and not UninstallSilent then
    if MsgBox('Delete your Horalux settings and styles too?' #13#13 + Settings, mbConfirmation,
      MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(Settings, True, True, True);
end;
