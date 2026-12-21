#ifndef MyAppVersion
  #define MyAppVersion "1.0.0"
#endif

#ifndef MyCertThumbprint
  #error MyCertThumbprint must be passed via /DMyCertThumbprint=...
#endif

[Setup]
AppId={{8F4C2A1E-9B7D-4E3A-A1C5-6D2E8F0B4C91}
AppName=Lyco Shell
AppVersion={#MyAppVersion}
AppPublisher=xyvarzy
DefaultDirName={autopf}\lyco-shell
DefaultGroupName=Lyco Shell
OutputDir=..\dist
OutputBaseFilename=lyco-shell-setup-v{#MyAppVersion}
Compression=lzma2/ultra64
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
WizardStyle=modern
SetupIconFile=..\assets\icons\lyco-shell.ico
UninstallDisplayIcon={app}\lyco-shell.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autostart"; Description: "Start Lyco Shell automatically at Windows logon"; GroupDescription: "Startup:"

[Files]
Source: "..\target\release\lyco-shell.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\lyco-settings\src-tauri\target\release\lyco-settings.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\lyco-shell.cer"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Lyco Shell\Lyco Shell"; Filename: "{app}\lyco-shell.exe"; WorkingDir: "{app}"
Name: "{autoprograms}\Lyco Shell\Lyco Settings"; Filename: "{app}\lyco-settings.exe"; WorkingDir: "{app}"
Name: "{autoprograms}\Lyco Shell\Uninstall Lyco Shell"; Filename: "{uninstallexe}"

[Run]
Filename: "{sys}\certutil.exe"; Parameters: "-addstore -f Root ""{app}\lyco-shell.cer"""; Flags: runhidden waituntilterminated
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command ""$a = New-ScheduledTaskAction -Execute '{win}\explorer.exe' -Argument ([char]34 + '{app}\lyco-shell.exe' + [char]34) -WorkingDirectory '{app}'; $t = New-ScheduledTaskTrigger -AtLogOn; $t.Delay = 'PT3S'; $s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew; $p = New-ScheduledTaskPrincipal -GroupId 'BUILTIN\Users' -RunLevel Limited; Register-ScheduledTask -TaskName 'LycoShell' -Action $a -Trigger $t -Settings $s -Principal $p -Description 'Auto-start Lyco Shell at logon' -Force"""; Tasks: autostart; Flags: runhidden waituntilterminated
Filename: "{win}\explorer.exe"; Parameters: """{app}\lyco-shell.exe"""; Description: "Launch Lyco Shell now"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /TN ""LycoShell"" /F"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveLycoTask"
Filename: "{sys}\certutil.exe"; Parameters: "-delstore Root {#MyCertThumbprint}"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveLycoCert"

[Code]
procedure StopRunningApps();
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM lyco-shell.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM lyco-settings.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(1500);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM lyco-shell.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM lyco-settings.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopRunningApps();
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    StopRunningApps();
  end;
end;
