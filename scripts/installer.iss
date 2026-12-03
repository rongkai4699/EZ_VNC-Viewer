[Setup]
AppId=org.ez-vnc.{#ProductName}
AppName={#ProductName}
AppVersion={#ProductVersion}
AppPublisher=rongkai
AppPublisherURL=https://github.com/rongkai4699
AppSupportURL=https://github.com/rongkai4699/{#ProductName}/issues
AppUpdatesURL=https://github.com/rongkai4699/{#ProductName}/releases/latest
VersionInfoVersion={#ProductVersion}
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0
#if ProductName == "EZ_VNC-Viewer"
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\EZ_VNC\{#ProductName}
#else
PrivilegesRequired=admin
DefaultDirName={autopf}\EZ_VNC\{#ProductName}
DisableDirPage=yes
#endif
DefaultGroupName=EZ_VNC
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\{#ProductName}.exe
LicenseFile={#Payload}\LICENSE
SetupIconFile={#ProductIcon}
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
RestartApplications=no
OutputBaseFilename={#ProductName}-Setup-win-x64

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

#if ProductName != "EZ_VNC-Viewer"
[Dirs]
Name: "{app}"; AfterInstall: ProtectServiceDirectory
#endif

[Files]
#if ProductName == "EZ_VNC-Viewer"
Source: "{#Payload}\*"; DestDir: "{app}"; Flags: recursesubdirs replacesameversion
#else
Source: "{#Payload}\*"; DestDir: "{app}"; Excludes: "{#ProductName}.exe,ez-vnc-installed.ini"; Flags: recursesubdirs replacesameversion
Source: "{#Payload}\{#ProductName}.exe"; DestDir: "{app}"; Permissions: users-readexec; Flags: replacesameversion
Source: "{#Payload}\ez-vnc-installed.ini"; DestDir: "{app}"; Permissions: users-readexec
#endif

[Icons]
Name: "{group}\{#ProductName}"; Filename: "{app}\{#ProductName}.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\{#ProductName}"; Filename: "{app}\{#ProductName}.exe"; WorkingDir: "{app}"; Tasks: desktopicon

#if ProductName != "EZ_VNC-Viewer"
[Code]
procedure SetPermissions(const Path, Options: String);
var
  ExitCode: Integer;
begin
  if not Exec(ExpandConstant('{sys}\icacls.exe'), '"' + Path + '" ' + Options,
              '', SW_HIDE, ewWaitUntilTerminated, ExitCode) or (ExitCode <> 0) then
    RaiseException('Could not set Windows permissions on ' + Path);
end;

procedure ProtectServiceDirectory();
begin
  // SYSTEM and Administrators inherit full access; Users can reach the launcher only.
  SetPermissions(ExpandConstant('{app}'),
    '/grant:r *S-1-5-18:(OI)(CI)F *S-1-5-32-544:(OI)(CI)F *S-1-5-32-545:RX /inheritance:r');
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then
    SetPermissions(ExpandConstant('{uninstallexe}'), '/grant:r *S-1-5-32-545:RX');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if CompareText(RemoveBackslashUnlessRoot(ExpandConstant('{app}')),
                 ExpandConstant('{autopf}\EZ_VNC\{#ProductName}')) <> 0 then
    Result := 'Install {#ProductName} in its Program Files folder so the Windows service files are protected.';
end;

function ReferencesInstalledFile(const ImagePath, FileName: String): Boolean;
var
  Prefix: String;
begin
  Prefix := '"' + ExpandConstant('{app}\' + FileName) + '" ';
  Result := CompareText(Copy(Trim(ImagePath), 1, Length(Prefix)), Prefix) = 0;
end;

function InitializeUninstall(): Boolean;
var
  Services: TArrayOfString;
  ServicesKey: String;
  Text: String;
  I: Integer;
begin
  ServicesKey := 'SYSTEM\CurrentControlSet\Services';
  Result := RegGetSubkeyNames(HKLM64, ServicesKey, Services);
  if not Result then
  begin
    SuppressibleMsgBox('Windows service registrations could not be checked. Try uninstalling again.',
      mbError, MB_OK, IDOK);
    Exit;
  end;
  for I := 0 to GetArrayLength(Services) - 1 do
  begin
    if RegQueryStringValue(HKLM64, ServicesKey + '\' + Services[I], 'ImagePath', Text) then
    begin
      if ReferencesInstalledFile(Text, '{#ProductName}.exe')
#if ProductName == "EZ_VNC-Server"
        or ReferencesInstalledFile(Text, 'Core\winvnc.exe')
#endif
      then
      begin
        SuppressibleMsgBox('Open {#ProductName} and choose Delete service before uninstalling. ' +
          'Windows service: ' + Services[I], mbError, MB_OK, IDOK);
        Result := False;
        Exit;
      end;
    end;
  end;
end;
#endif
