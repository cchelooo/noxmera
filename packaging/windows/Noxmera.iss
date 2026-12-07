; Build through scripts/installer-windows.ps1. AppId must stay stable across releases.
#define ProductionAppId "C5183A2C-3775-4D87-9418-9D8657B9CE1B"
#ifndef AppId
  #define AppId ProductionAppId
#endif
#ifndef AppName
  #define AppName "Noxmera Launcher"
#endif
#ifndef OutputBaseName
  #define OutputBaseName "Noxmera-Setup-" + AppVersion + "-windows-x64"
#endif

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Noxmera
VersionInfoVersion={#NumericVersion}
DefaultDirName={localappdata}\Programs\Noxmera
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseName}
SetupIconFile={#RepoRoot}\assets\app\icon.ico
UninstallDisplayIcon={app}\Noxmera.exe
UninstallDisplayName={#AppName}
UninstallLogMode=append
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
AppMutex=Local\NoxmeraLauncher.Running
SetupMutex=Local\NoxmeraInstaller.{#AppId}
CloseApplications=no
RestartApplications=no
SetupLogging=yes
UninstallLogging=yes
#ifdef SignToolName
; Authenticode via compile-installer-windows.ps1 -Sign (Setup and uninstaller).
SignTool={#SignToolName}
SignedUninstaller=yes
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#PackageDir}\Noxmera.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\GPUI_LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\Nunito_LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\PressStart2P_LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\IconAssets\*"; DestDir: "{app}\IconAssets"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#PackageDir}\CatPackAssets\*"; DestDir: "{app}\CatPackAssets"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#PackageDir}\ThirdPartyLicenses\*"; DestDir: "{app}\ThirdPartyLicenses"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#RepoRoot}\packaging\windows\README.txt"; DestDir: "{app}"; Flags: ignoreversion

#if AppId == ProductionAppId
; noxmera:// opens shared-instance links (the https share page links to it).
; Test installers use another AppId and leave the real handler alone.
[Registry]
Root: HKCU; Subkey: "Software\Classes\noxmera"; ValueType: string; ValueName: ""; ValueData: "URL:Noxmera"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\noxmera"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\noxmera\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\Noxmera.exe"",0"
Root: HKCU; Subkey: "Software\Classes\noxmera\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Noxmera.exe"" ""%1"""
#endif

[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\Noxmera.exe"; WorkingDir: "{app}"; AppUserModelID: "com.noxmera.native"
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\Noxmera.exe"; WorkingDir: "{app}"; AppUserModelID: "com.noxmera.native"; Tasks: desktopicon

[Run]
Filename: "{app}\Noxmera.exe"; Description: "{cm:LaunchProgram,{#AppName}}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent; Check: IsManualInstall
Filename: "{app}\Noxmera.exe"; WorkingDir: "{app}"; Flags: nowait; Check: RestartAfterUpdate

[Code]
function UpdateMode: String;
begin
  Result := ExpandConstant('{param:NOXMERAUPDATE|}');
end;

function IsManualInstall: Boolean;
begin
  Result := UpdateMode = '';
end;

function RestartAfterUpdate: Boolean;
begin
  Result := UpdateMode = 'restart';
end;

// No user-data files, registry credentials or recursive delete entries belong here.
