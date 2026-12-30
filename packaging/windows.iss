; 빌드: powershell -File packaging/build-windows.ps1
#ifndef AppVersion
  #error AppVersion이 필요합니다
#endif
; 시험용 설치가 실제 설치와 섞이지 않도록 바꿔 넣을 수 있는 값
#ifndef AppName
  #define AppName "Relay Tray"
#endif
#ifndef AppGuid
  #define AppGuid "9E0A6C0B-6C1B-4B52-9D8E-2B7C3F6A51D4"
#endif
#ifndef StartupValue
  #define StartupValue "RelayTray"
#endif
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"

[Setup]
AppId={{{#AppGuid}}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=shim9610
AppPublisherURL=https://github.com/shim9610/relay-tray
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile=..\LICENSE
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\relay-tray.exe
OutputDir=..\target\installer
OutputBaseFilename=relay-tray-{#AppVersion}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ShowLanguageDialog=auto
; 앱 종료는 아래 PrepareToInstall에서 릴레이까지 정상적으로 정리한다.
CloseApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"

[CustomMessages]
en.Startup=Run at startup
ko.Startup=시작프로그램에 등록
en.StartupGroup=Startup:
ko.StartupGroup=자동 실행:
en.Running=Relay Tray is running. Setup will close it, and open remote sessions will be disconnected.%n%nContinue?
ko.Running=Relay Tray가 실행 중입니다. 설치하려면 종료해야 하며, 열려 있는 원격 세션의 연결이 끊어집니다.%n%n계속할까요?
en.Cancelled=Setup was cancelled. Relay Tray is still running.
ko.Cancelled=설치를 취소했습니다. Relay Tray는 계속 실행 중입니다.
en.CannotClose=Relay Tray could not be closed. Quit it from the tray icon, then try again.
ko.CannotClose=Relay Tray를 종료하지 못했습니다. 트레이 아이콘에서 종료한 뒤 다시 시도하세요.

[Tasks]
; 업그레이드할 때는 앱에서 바꾼 등록 상태를 건드리지 않도록 묻지 않는다.
Name: "startup"; Description: "{cm:Startup}"; GroupDescription: "{cm:StartupGroup}"; Check: not IsUpgrade
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\relay-tray.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\target\installer\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\relay-tray.exe"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\relay-tray.exe"; Tasks: desktopicon

[Registry]
; 앱의 스위치가 쓰는 값과 형식이 같아야 앱에서 켜짐으로 보인다. (src/os/windows.rs)
Root: HKCU; Subkey: "{#RunKey}"; ValueType: string; ValueName: "{#StartupValue}"; ValueData: """{app}\relay-tray.exe"" --autostart"; Tasks: startup

[Run]
Filename: "{app}\relay-tray.exe"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[Code]
function IsUpgrade: Boolean;
begin
  Result := RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1');
end;

function QuitApp(Exe: String): Boolean;
var
  Code: Integer;
begin
  Result := Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if CheckForMutexes('Local\RelayTray') and
    (SuppressibleMsgBox(CustomMessage('Running'), mbConfirmation, MB_YESNO, IDYES) <> IDYES) then
  begin
    Result := CustomMessage('Cancelled');
    exit;
  end;
  { 설치 폴더 밖에서 실행 중인 앱도 종료할 수 있게 새 exe를 임시로 풀어 쓴다. }
  ExtractTemporaryFile('relay-tray.exe');
  if not QuitApp(ExpandConstant('{tmp}\relay-tray.exe')) then
    Result := CustomMessage('CannotClose');
end;

function InitializeUninstall: Boolean;
begin
  Result := QuitApp(ExpandConstant('{app}\relay-tray.exe'));
  if not Result then
    SuppressibleMsgBox(CustomMessage('CannotClose'), mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Value: String;
begin
  { 다른 위치의 exe가 등록되어 있으면 남겨 둔다. }
  if (Step = usUninstall) and RegQueryStringValue(HKCU, '{#RunKey}', '{#StartupValue}', Value) and
    (Pos(Lowercase(ExpandConstant('"{app}\relay-tray.exe"')), Lowercase(Value)) = 1) then
    RegDeleteValue(HKCU, '{#RunKey}', '{#StartupValue}');
end;
