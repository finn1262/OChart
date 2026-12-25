; OChart Inno Setup script (Inno Setup 6).
;
; Built by `cargo xtask package`, which passes:
;   /DAppVersion=0.1.0-beta.1  /DAppVersionQuad=0.1.0.0  /DAppExe=<path to ochart.exe>
;   /DOutputDir=<repo>/dist    /DLicenseFile=...  /DReadmeFile=...  /DChangeLogFile=...
;   /DApacheLicenseFile=...    /DThirdPartyFile=...
;
; Installer properties: per-user install (no admin), default directory
; {localappdata}\Programs\OChart, Start Menu shortcut under {userprograms}\OChart,
; registered uninstaller, optional desktop icon (unchecked by default).
; User data in {localappdata}\OChart is never removed by the installer; the uninstaller
; asks before removing it (silent uninstall keeps user data).

#ifndef AppVersion
  #define AppVersion "0.1.0-beta.1"
#endif
#ifndef AppVersionQuad
  #define AppVersionQuad "0.1.0.0"
#endif
#ifndef AppExe
  #define AppExe "..\target\release\ochart.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif
#ifndef LicenseFile
  #define LicenseFile "..\LICENSE"
#endif
#ifndef ApacheLicenseFile
  #define ApacheLicenseFile "..\LICENSE-APACHE"
#endif
#ifndef ReadmeFile
  #define ReadmeFile "..\README.md"
#endif
#ifndef ChangeLogFile
  #define ChangeLogFile "..\CHANGELOG.md"
#endif
#ifndef ThirdPartyFile
  #define ThirdPartyFile "..\docs\third-party-notices.md"
#endif

#define AppName "OChart"
#define AppPublisher "OChart contributors"
#define AppUrl "https://github.com/finn1262/OChart"
#define AppExeName "ochart.exe"

[Setup]
; Keep this AppId stable across versions so upgrades replace the previous install.
AppId={{B6C1B0B4-6B7E-4B8B-9C36-0E6C9E6A7D21}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
VersionInfoVersion={#AppVersionQuad}
VersionInfoProductVersion={#AppVersionQuad}
VersionInfoTextVersion={#AppVersion}
VersionInfoProductTextVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\OChart
DefaultGroupName=OChart
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename=ochart-{#AppVersion}-windows-x64-setup
SetupIconFile=ochart.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName} {#AppVersion}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
LicenseFile={#LicenseFile}
AllowNoIcons=yes
ChangesAssociations=no
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#ReadmeFile}"; DestDir: "{app}"; DestName: "README.md"; Flags: ignoreversion
Source: "{#ChangeLogFile}"; DestDir: "{app}"; DestName: "CHANGELOG.md"; Flags: ignoreversion
Source: "{#LicenseFile}"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#ApacheLicenseFile}"; DestDir: "{app}"; DestName: "LICENSE-APACHE.txt"; Flags: ignoreversion
Source: "{#ThirdPartyFile}"; DestDir: "{app}"; DestName: "THIRD-PARTY-NOTICES.md"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\OChart\OChart"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; Comment: "{#AppName} - native local-first charting workstation"; AppUserModelID: "OChart.OChart"
Name: "{userdesktop}\OChart"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; Comment: "{#AppName} - native local-first charting workstation"; Tasks: desktopicon; AppUserModelID: "OChart.OChart"

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: string;
begin
  // User data lives in %LOCALAPPDATA%\OChart, outside the install directory.
  // Keep it by default; ask once at the end of an interactive uninstall.
  if CurUninstallStep = usPostUninstall then
  begin
    if not UninstallSilent then
    begin
      DataDir := ExpandConstant('{localappdata}\OChart');
      if DirExists(DataDir) then
      begin
        if MsgBox('Also remove your OChart user data (workspaces, layouts, alerts, settings and logs)?' + #13#10 + #13#10 + DataDir + #13#10#13#10 + 'Choose No to keep your data for a later reinstall.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
          DelTree(DataDir, True, True, True);
      end;
    end;
  end;
end;
