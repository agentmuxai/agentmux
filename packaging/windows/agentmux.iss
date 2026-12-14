; AgentMux Windows installer (Inno Setup 6) — native CEF.
;
; Built fresh after the Tauri removal (the old tauri-action NSIS/WiX path is gone).
; Packages a `task package:release` portable into a per-user install that runs in
; INSTALLED mode (per-user data dir), NOT portable mode — achieved by omitting the
; `agentmux-portable.marker` (+ the seed `data\` and `README.txt`), exactly like
; scripts/package-msix.ps1's staging. See agentmux-common::runtime_mode.
;
; Invoke via scripts/package-installer.ps1 (or `task package:installer`), which
; passes these defines:
;   /DAppVersion=<x.y.z>  /DSourceDir=<portable dir>  /DOutputDir=<output dir>

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#ifndef SourceDir
  #error SourceDir is required (the unpacked portable folder)
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

#define AppName "AgentMux"
#define AppExe "agentmux.exe"
#define AppPublisher "AgentMux"
#define AppURL "https://github.com/agentmuxai/agentmux"
; Repo-relative icon (this .iss lives in packaging/windows/).
#define IconFile "..\..\crates\cef\resources\win\agentmux.ico"

[Setup]
; Stable AppId — keep constant across versions so upgrades replace in place.
AppId={{8654EA96-8EAA-4845-ADE9-352ADA712BC0}}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Per-user install → no UAC elevation (the build is unsigned; keeps testing simple).
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=AgentMux-{#AppVersion}-x64-setup
; The installer's own .exe icon + Add/Remove Programs icon.
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName} {#AppVersion}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked
; Two firewall rules by port, which no later update or build at another path needs again (SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.1, 4.5).
; Left unticked or declined, the first time LAN is turned on does it instead.
Name: "lanfirewall"; Description: "Allow &LAN access (asks for administrator permission)"; GroupDescription: "Network:"; Flags: unchecked

[InstallDelete]
; The frontend is one folder shared by every version, and each build names its bundles by content hash, so an upgrade that
; only added files left every earlier version's bundles behind (several 3 MB entry bundles, about 330 MB after a few dozen
; upgrades). Setup removes the folder just before it lays down this version's, for a per-user and an all-users install alike.
; Nothing older needs it: index.html is already this version's, and the files of the runtime\ folder stay.
Type: filesandordirs; Name: "{app}\runtime\frontend"

[Files]
; agentmux.exe (root launcher) + the whole runtime\ tree. Deliberately NOT shipping
; the portable marker / seed data\ / README.txt (→ installed-mode data dir).
Source: "{#SourceDir}\agentmux.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\runtime\*"; DestDir: "{app}\runtime"; Flags: ignoreversion recursesubdirs createallsubdirs
; Ship the icon so shortcuts reference a stable file (independent of exe icon embedding).
Source: "{#IconFile}"; DestDir: "{app}"; DestName: "agentmux.ico"; Flags: ignoreversion

[Icons]
; /NOICONS means no Start Menu folder. Setup only honours that switch itself on the program group page,
; which this script turns off, so the two group entries read it here.
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\agentmux.ico"; Check: not NoIconsRequested
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"; Check: not NoIconsRequested
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\agentmux.ico"; Tasks: desktopicon

[Registry]
; agentmux:// links open in AgentMux (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18). HKA is this
; user's classes for a per-user install. The link goes after "--": the launcher reads nothing after it but the link
; (crates/launcher/src/launch_link.rs), so a link that closes the quote adds no flag. The last install to run owns it,
; and its uninstall removes it.
Root: HKA; Subkey: "Software\Classes\agentmux"; ValueType: string; ValueName: ""; ValueData: "URL:AgentMux link"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\agentmux"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\agentmux\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\agentmux.ico"""
Root: HKA; Subkey: "Software\Classes\agentmux\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" -- ""%1"""

[Run]
; The helper asks Windows for administrator permission itself, and only when a rule has to change.
Filename: "{app}\{#AppExe}"; Parameters: "--configure-lan-firewall"; Tasks: lanfirewall; Flags: runhidden waituntilterminated
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Start at login registers a Scheduled Task that runs {app}\agentmux.exe. Without this an uninstall leaves it behind,
; pointing at nothing (SPEC_START_WITH_OS_2026_09_25.md G6, G7). The verb removes the entry only when it runs a file from
; this install's folder, so a dev build's or another install's entry stays; no entry is a success.
Filename: "{app}\{#AppExe}"; Parameters: "--remove-autostart-for-this-install"; Flags: runhidden skipifdoesntexist; RunOnceId: "RemoveLoginEntry"
; The two LAN firewall rules go with the install. Nothing to remove asks for no administrator prompt.
Filename: "{app}\{#AppExe}"; Parameters: "--remove-lan-firewall"; Flags: runhidden skipifdoesntexist; RunOnceId: "RemoveLanFirewall"

[Code]
#include "prune-old-versions.iss"

// True when setup was started with /NOICONS (winget or a script may pass it).
function NoIconsRequested: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/NOICONS') = 0 then
      Result := True;
end;

// Every earlier version's agentmux-<v>.exe, agentmux-<v>.dll and agentmux-srv-<v>-windows.<arch>.exe stays in runtime\
// after an upgrade (a running old version's files are never overwritten), about 95 MB a version. The launcher prunes
// them too, but only ten minutes into a run and only when it can delete (an all-users install under Program Files runs it
// unelevated and every removal is refused), so setup does it once its own files are in place, for a per-user and an
// all-users install alike. It keeps this version and the newest older one (the way back); a file in use is skipped and
// setup never fails on it.
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    PruneOldVersions(ExpandConstant('{app}\runtime'), '{#AppVersion}');
end;
