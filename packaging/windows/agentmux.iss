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
; Setup never closes a running AgentMux: each version has its own folder and the one shared file, the root launcher, is
; renamed aside (MoveLauncherAside), so a running version, of any channel, goes on running and starts the new one next time.
; The Restart Manager's close would only end a person's running AgentMux for nothing.
CloseApplications=no
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked
; Two firewall rules by port, which no later update or build at another path needs again (SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.1, 4.5).
; Left unticked or declined, the first time LAN is turned on does it instead.
Name: "lanfirewall"; Description: "Allow &LAN access (asks for administrator permission)"; GroupDescription: "Network:"; Flags: unchecked

[Files]
; The list of this version's program files with their hashes, read by installed-whole.iss and never installed. It is first
; because of solid compression: a file taken out early costs nothing to reach.
#ifdef FileList
Source: "{#FileList}"; DestName: "install-files.txt"; Flags: dontcopy
#endif
; agentmux.exe (root launcher) + this version's own folder, runtime\<version>\ (the host, the server, the CEF files, tools\ and
; frontend\). One folder per version: a running version's files are never replaced, so another channel or window on an older
; version no longer makes this setup fail (SPEC_RUNTIME_FOLDER_PER_VERSION_2026_12_19.md). Deliberately NOT shipping the seed
; data\ / README.txt (-> installed-mode data dir).
Source: "{#SourceDir}\runtime\*"; DestDir: "{app}\runtime\{#AppVersion}"; Flags: ignoreversion recursesubdirs createallsubdirs; Check: ProgramFilesNeeded
; The launcher comes after its folder is whole, and the old one is moved aside only now: a setup killed or cut off by power
; loss before this line leaves the old launcher and the old version's folder, which start.
Source: "{#SourceDir}\agentmux.exe"; DestDir: "{app}"; Flags: ignoreversion; Check: ProgramFilesNeeded; BeforeInstall: MoveLauncherAside
; Ship the icon so shortcuts reference a stable file (independent of exe icon embedding).
Source: "{#IconFile}"; DestDir: "{app}"; DestName: "agentmux.ico"; Flags: ignoreversion

[UninstallDelete]
; The version folders of earlier setups, whatever pruning left, the flat layout's files and the old launchers moved aside are
; not all in this install's file list: remove the whole runtime folder and the launchers set aside (`agentmux.exe.old-*`).
Type: filesandordirs; Name: "{app}\runtime"
Type: files; Name: "{app}\agentmux.exe.old-*"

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
  { The old root launcher, moved aside so the new one can be copied while it runs; '' when none was. }
  LauncherAside: String;
  { This very version is already installed whole (installed-whole.iss): its program files are left as they are. }
  AlreadyWhole: Boolean;
  { True when the launcher cannot be moved aside, so a running one is in this setup's way. }
  LauncherStays: Boolean;
  { runtime\<this version>\ was there before this setup: it is a repair or an install over one. }
  HadVersionFolder: Boolean;

#include "installed-whole.iss"
#include "running-instances.iss"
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

// The Check of the program files in [Files].
function ProgramFilesNeeded: Boolean;
begin
  Result := not AlreadyWhole;
end;

// The root launcher is the one file every version shares, and a running executable cannot be overwritten but can be renamed:
// move it aside (agentmux.exe.old-<its version>) so the new one is copied beside it, and the old launcher goes on running from
// its own file. A launcher moved aside that is not running is deleted at the end of setup, a running one by the launcher's next
// start or the next setup. Returns False when the rename is refused, which (with a running launcher) is what
// running-instances.iss then names.
function TryMoveLauncherAside: Boolean;
var
  Launcher, Version, Aside: String;
  N: Integer;
begin
  Result := True;
  Launcher := ExpandConstant('{app}\{#AppExe}');
  if not FileExists(Launcher) then
    Exit;
  if not GetVersionNumbersString(Launcher, Version) then
    Version := '0';
  Aside := Launcher + '.old-' + Version;
  N := 0;
  while FileExists(Aside) do
  begin
    N := N + 1;
    Aside := Launcher + '.old-' + Version + '-' + IntToStr(N);
  end;
  if RenameFile(Launcher, Aside) then
  begin
    LauncherAside := Aside;
    Log('launcher: moved ' + Launcher + ' aside to ' + Aside);
  end
  else
  begin
    Log('launcher: could not move ' + Launcher + ' aside (a running launcher holds it?)');
    Result := False;
  end;
end;

// Asked before anything is copied: it is moved aside and put straight back, so the install keeps its launcher while the
// version folder is copied.
function LauncherCanBeMoved: Boolean;
begin
  Result := TryMoveLauncherAside;
  if LauncherAside <> '' then
    if RenameFile(LauncherAside, ExpandConstant('{app}\{#AppExe}')) then
    begin
      LauncherAside := '';
      Log('launcher: put back until the new one is copied');
    end;
end;

// Just before the new launcher is copied. A rename refused here leaves setup's own error on the copy.
procedure MoveLauncherAside;
begin
  TryMoveLauncherAside;
end;

// An install that comes from the flat layout is upgraded by the OLD launcher's hand-off script (the running launcher's own, which
// this setup cannot change). It verifies the upgrade by looking for runtime\agentmux-<version>.exe and runtime\frontend\index.html
// at the flat paths; the old frontend is still there, and the host is in this version's folder, so without a file at the flat
// path the upgrade ends in a false "update failed" although the app comes back. Leave a hard link (a copy where the volume has
// no hard links) to the host at the flat path, only when the install still has the flat frontend. It is one more name for the
// same file: the launcher runs the version folder, and the prune treats the link as the flat file of this version, so it goes
// with the flat layout (spec section 8).
procedure PlaceTransitionLink;
var
  Runtime, Name, Flat, InFolder: String;
  Code: Integer;
begin
  Runtime := ExpandConstant('{app}\runtime');
  if not FileExists(Runtime + '\frontend\index.html') then
    Exit;
  Name := 'agentmux-{#AppVersion}.exe';
  Flat := Runtime + '\' + Name;
  InFolder := Runtime + '\{#AppVersion}\' + Name;
  if FileExists(Flat) or (not FileExists(InFolder)) then
    Exit;
  if Exec(ExpandConstant('{cmd}'), '/c mklink /H "' + Flat + '" "' + InFolder + '"', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0) and FileExists(Flat) then
    Log('transition: linked ' + Flat + ' to ' + InFolder)
  else if FileCopy(InFolder, Flat, False) then
    Log('transition: copied ' + InFolder + ' to ' + Flat + ' (no hard link)')
  else
    Log('transition: could not place ' + Flat + '; the old launcher will report a failed update although the app starts');
end;

// Removes every agentmux.exe.old-* the earlier setups set aside and that is not running (a running one cannot be deleted).
procedure RemoveOldLaunchers;
var
  Find: TFindRec;
  App: String;
begin
  App := ExpandConstant('{app}');
  if FindFirst(App + '\{#AppExe}.old-*', Find) then
  begin
    try
      repeat
        if (Find.Attributes and FILE_ATTRIBUTE_DIRECTORY) = 0 then
          if not DeleteFile(App + '\' + Find.Name) then
            Log('launcher: ' + Find.Name + ' is still running; the next setup or launcher start removes it');
      until not FindNext(Find);
    finally
      FindClose(Find);
    end;
  end;
end;

// If setup stops after the launcher was moved aside and before the new one is in place, put the old one back: shortcuts and
// the login entry point at it.
procedure DeinitializeSetup;
var
  Launcher: String;
begin
  if LauncherAside <> '' then
  begin
    Launcher := ExpandConstant('{app}\{#AppExe}');
    if (not FileExists(Launcher)) and FileExists(LauncherAside) then
      if RenameFile(LauncherAside, Launcher) then
        Log('launcher: restored the previous launcher');
  end;
end;

// Every earlier version keeps its own folder, runtime\<v>\ (about 555 MB), after an upgrade: a running old version's files are
// never overwritten. The launcher prunes them too, but only ten minutes into a run and only when it can delete (an all-users
// install under Program Files runs it unelevated and every removal is refused), so setup does it once its own files are in
// place, for a per-user and an all-users install alike. It keeps this version and the newest older one (the way back), in
// either layout; a folder or a file in use is skipped and setup never fails on it.
procedure CurStepChanged(CurStep: TSetupStep);
var
  RuntimeDir: String;
begin
  RuntimeDir := ExpandConstant('{app}\runtime');
  if CurStep = ssInstall then
  begin
    // Before any file is copied: can the running launcher be moved aside (it cannot be overwritten, only renamed)? If a program
    // holds it (the rename is refused) or runs from this version's own folder (the same version installed again while it runs),
    // say which one and stop with nothing changed (running-instances.iss). The launcher is moved and put straight back, so
    // shortcuts go on working while setup waits and after it refuses. None of that when this very version is already here
    // whole: nothing is replaced, so a running AgentMux is in nobody's way (installed-whole.iss).
    HadVersionFolder := DirExists(RuntimeDir + '\{#AppVersion}');
    AlreadyWhole := InstalledWhole;
    if not AlreadyWhole then
    begin
      LauncherStays := not LauncherCanBeMoved;
      StopIfAgentMuxRuns;
    end;
  end
  else if CurStep = ssPostInstall then
  begin
    PlaceTransitionLink;
    PruneOldVersions(RuntimeDir, '{#AppVersion}');
    RemoveOldLaunchers;
    // The mark of a complete install: the server reads its time to end the notice of an update that was refused before this
    // (crates/srv-core/src/backend/update/desktop_notice.rs). A setup that stops halfway never gets here. Where the version's
    // folder was already there (a repair), the files are checked first, so one finished with a file skipped writes nothing; a
    // new folder is not read again: that is seconds of downtime on every upgrade.
    if AlreadyWhole or (not HadVersionFolder) or ListedFilesMatch then
    begin
      if not SaveStringToFile(RuntimeDir + '\{#AppVersion}\setup-done.txt', '{#AppVersion}', False) then
        Log('could not write setup-done.txt');
    end
    else
      Log('setup-done.txt not written: the installed files do not match the list');
  end;
end;
