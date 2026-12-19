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

[Files]
; agentmux.exe (root launcher) + the whole runtime\ tree. Deliberately NOT shipping
; the portable marker / seed data\ / README.txt (→ installed-mode data dir).
Source: "{#SourceDir}\agentmux.exe"; DestDir: "{app}"; Flags: ignoreversion
; runtime\ except the frontend, which has its own entry below so the old frontend stays until the new one is whole.
Source: "{#SourceDir}\runtime\*"; DestDir: "{app}\runtime"; Excludes: "\frontend\*"; Flags: ignoreversion recursesubdirs createallsubdirs
; The frontend is one folder shared by every version, and each build names its bundles by content hash, so an upgrade that
; only added files left every earlier version's bundles behind (several 3 MB entry bundles, about 330 MB after a few dozen
; upgrades). Setup copies this version's frontend beside the old one (frontend.next) and SwapFrontend in [Code] replaces
; the old frontend only after the copy is complete, so an aborted install leaves the old frontend usable.
Source: "{#SourceDir}\runtime\frontend\*"; DestDir: "{app}\runtime\frontend.next"; Flags: ignoreversion recursesubdirs createallsubdirs
; Ship the icon so shortcuts reference a stable file (independent of exe icon embedding).
Source: "{#IconFile}"; DestDir: "{app}"; DestName: "agentmux.ico"; Flags: ignoreversion

[UninstallDelete]
; The frontend is swapped into place by [Code], so its files are recorded under frontend.next in the uninstall log;
; remove the frontend folder itself (and any swap leftovers) on uninstall.
Type: filesandordirs; Name: "{app}\runtime\frontend"
Type: filesandordirs; Name: "{app}\runtime\frontend.next"
Type: filesandordirs; Name: "{app}\runtime\frontend.old"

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
var
  InstallStarted: Boolean;
  FrontendSwapFailed: Boolean;

#include "prune-old-versions.iss"
#include "running-instances.iss"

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

// Copy FromDir's files and subdirectories into ToDir. With SkipTopIndex, index.html at FromDir's root is left for
// last, so a copy that fails leaves the old index.html pointing at its own assets.
function CopyTree(const FromDir, ToDir: String; SkipTopIndex: Boolean): Boolean;
var
  Find: TFindRec;
  Src, Dst: String;
begin
  Result := ForceDirectories(ToDir);
  if Result then
  begin
    if FindFirst(FromDir + '\*', Find) then
    begin
      try
        repeat
          if (Find.Name <> '.') and (Find.Name <> '..') then
          begin
            Src := FromDir + '\' + Find.Name;
            Dst := ToDir + '\' + Find.Name;
            if (Find.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0 then
            begin
              if not CopyTree(Src, Dst, False) then
                Result := False;
            end
            else if (not SkipTopIndex) or (CompareText(Find.Name, 'index.html') <> 0) then
            begin
              if not FileCopy(Src, Dst, False) then
              begin
                Log('frontend: could not copy ' + Src + ' to ' + Dst);
                Result := False;
              end;
            end;
          end;
        until not FindNext(Find);
      finally
        FindClose(Find);
      end;
    end;
  end;
end;

// If an earlier setup stopped between moving the old frontend aside and moving the new one into place, put the old
// frontend back before this setup touches anything.
procedure RestoreFrontendIfMissing;
var
  RuntimeDir, Frontend, Old: String;
begin
  RuntimeDir := ExpandConstant('{app}\runtime');
  Frontend := RuntimeDir + '\frontend';
  Old := RuntimeDir + '\frontend.old';
  if (not FileExists(Frontend + '\index.html')) and FileExists(Old + '\index.html') then
  begin
    if DirExists(Frontend) then
      DelTree(Frontend, True, True, True);
    if not DirExists(Frontend) then
      if RenameFile(Old, Frontend) then
        Log('frontend: restored the previous frontend from frontend.old');
  end;
end;

// Replace the old frontend with the complete new one that setup copied to frontend.next. The old folder stays untouched
// until frontend.next has index.html, and is put back if moving the new one into place fails. If the old folder cannot be
// moved aside (a process has it open or as its working directory), copy the new files over it instead, index.html last.
// Setup fails (non-zero) rather than leaving an incomplete frontend in place.
procedure SwapFrontend(const RuntimeDir: String);
var
  Frontend, Next, Old: String;
  Fallback: Boolean;
begin
  Frontend := RuntimeDir + '\frontend';
  Next := RuntimeDir + '\frontend.next';
  Old := RuntimeDir + '\frontend.old';
  if not FileExists(Next + '\index.html') then
  begin
    Log('frontend: the new frontend at ' + Next + ' is incomplete; keeping the current frontend');
    FrontendSwapFailed := True;
    RaiseException('The new frontend was not installed completely (' + Next + '\index.html is missing). Setup did not replace the existing frontend.');
  end;
  if DirExists(Old) then
    if not DelTree(Old, True, True, True) then
      Log('frontend: could not remove the old swap folder at ' + Old);
  Fallback := False;
  if DirExists(Frontend) then
  begin
    if not RenameFile(Frontend, Old) then
    begin
      Log('frontend: could not move the existing frontend aside (' + Frontend + ' -> ' + Old + '); copying the new frontend over it');
      Fallback := True;
    end;
  end;
  if Fallback then
  begin
    if (not CopyTree(Next, Frontend, True)) or (not FileCopy(Next + '\index.html', Frontend + '\index.html', False)) then
    begin
      Log('frontend: could not copy the new frontend over ' + Frontend);
      FrontendSwapFailed := True;
      RaiseException('Could not replace the frontend (' + Frontend + ').');
    end;
    DelTree(Next, True, True, True);
    Log('frontend: copied the new frontend over ' + Frontend);
  end
  else
  begin
    if not RenameFile(Next, Frontend) then
    begin
      if DirExists(Old) and not DirExists(Frontend) then
        if not RenameFile(Old, Frontend) then
          Log('frontend: could not restore the previous frontend (' + Old + ' -> ' + Frontend + ')');
      Log('frontend: could not move the new frontend into place (' + Next + ' -> ' + Frontend + ')');
      FrontendSwapFailed := True;
      RaiseException('Could not move the new frontend into place (' + Next + ' -> ' + Frontend + ').');
    end;
    if DirExists(Old) then
      if not DelTree(Old, True, True, True) then
        Log('frontend: could not remove the previous frontend at ' + Old);
    Log('frontend: installed the new frontend at ' + Frontend);
  end;
end;

procedure DeinitializeSetup;
begin
  if InstallStarted then
    RestoreFrontendIfMissing;
end;

// A swap failure raises an exception from CurStepChanged(ssPostInstall), which Inno Setup logs and continues from;
// return a nonzero exit code so a silent upgrade reports failure instead of success.
function GetCustomSetupExitCode: Integer;
begin
  if FrontendSwapFailed then
    Result := 4
  else
    Result := 0;
end;

// Every earlier version's agentmux-<v>.exe, agentmux-<v>.dll and agentmux-srv-<v>-windows.<arch>.exe stays in runtime\
// after an upgrade (a running old version's files are never overwritten), about 95 MB a version. The launcher prunes
// them too, but only ten minutes into a run and only when it can delete (an all-users install under Program Files runs it
// unelevated and every removal is refused), so setup does it once its own files are in place, for a per-user and an
// all-users install alike. It keeps this version and the newest older one (the way back); a file in use is skipped and
// setup never fails on it.
procedure CurStepChanged(CurStep: TSetupStep);
var
  RuntimeDir, Next: String;
begin
  RuntimeDir := ExpandConstant('{app}\runtime');
  if CurStep = ssInstall then
  begin
    // Before any file is copied: a program of this folder that still runs (another channel) would make the copy fail with
    // "access denied"; say which one, and stop with nothing changed (running-instances.iss).
    StopIfAgentMuxRuns;
    InstallStarted := True;
    // A previous attempt that stopped while copying its frontend leaves frontend.next behind; start this copy clean.
    Next := RuntimeDir + '\frontend.next';
    if DirExists(Next) then
      DelTree(Next, True, True, True);
    RestoreFrontendIfMissing;
  end
  else if CurStep = ssPostInstall then
  begin
    SwapFrontend(RuntimeDir);
    PruneOldVersions(RuntimeDir, '{#AppVersion}');
  end;
end;
