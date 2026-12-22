// Included into [Code] of agentmux.iss.
//
// A setup install keeps one folder per version (runtime\<version>\), so setup never replaces a file that a running version uses.
// The one file every version shares is the root launcher, agentmux.exe, and a running executable cannot be overwritten (it can be
// renamed: MoveLauncherAside in agentmux.iss does that). When the rename is refused, copying the new launcher over the running one
// would fail with a bare "access denied", so setup looks for the program that holds it and says so: the person gets a Retry/Cancel
// box naming it; a silent setup (the in-app update) logs one `AGENTMUX_RUNNING:` line, which the updater shows, and stops with
// nothing changed.
//
// For setup, only a program that holds a file it replaces counts: the root launcher (when the rename was refused) and any program
// in this version's own folder (runtime\<version>\, installed again while it runs). A host or a server in another version's
// folder is not replaced. The uninstaller removes every version, so for it every one counts, and a launcher moved aside too
// (InitializeUninstall). A program whose path Windows will not show (an elevated one, when this is not) is not seen, and setup or
// the uninstaller goes on as before.

const
  // How long a silent setup waits for programs that are on their way out (the old version's host after its launcher exited).
  RunningPatienceMs = 20000;

// Escape a path for a PowerShell single-quoted string. PowerShell treats the ASCII apostrophe and the
// typographic single quotes (U+2018..U+201B) as delimiters, so each is doubled (ps_quote in
// crates/launcher/src/upgrade_restart.rs does the same).
function PsQuote(Value: String): String;
begin
  Result := Value;
  StringChangeEx(Result, '''', '''''', True);
  StringChangeEx(Result, #$2018, #$2018#$2018, True);
  StringChangeEx(Result, #$2019, #$2019#$2019, True);
  StringChangeEx(Result, #$201A, #$201A#$201A, True);
  StringChangeEx(Result, #$201B, #$201B#$201B, True);
end;

// The processes that run from a file under the install folder, as `<process id>|<path>` lines; False when the question could not
// be asked (setup then goes on as it did before). The file is written as UTF-8 (with the byte order mark Windows PowerShell adds and
// Inno reads) because a path with a letter outside ASCII (a typographic apostrophe, an accented user name) would otherwise come
// back as `?` and never match the install folder.
function ListRunningPaths(var Lines: TArrayOfString): Boolean;
var
  OutFile, PsDir, PsOut, Params: String;
  Code: Integer;
  Started: Boolean;
begin
  Result := False;
  OutFile := ExpandConstant('{tmp}\agentmux-running.txt');
  DeleteFile(OutFile);
  PsDir := PsQuote(ExpandConstant('{app}') + '\');
  PsOut := PsQuote(OutFile);
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference = ''Stop''; $d = ''' + PsDir +
    '''; $p = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($d, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { [string]$_.ProcessId + ''|'' + $_.ExecutablePath }); Set-Content -LiteralPath ''' +
    PsOut + ''' -Value $p -Encoding UTF8"';
  Started := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Params, '', SW_HIDE, ewWaitUntilTerminated, Code);
  if not Started then
  begin
    Log('running programs: could not look (PowerShell did not run); going on');
    Exit;
  end;
  if Code <> 0 then
  begin
    Log('running programs: could not look (code ' + IntToStr(Code) + '); going on');
    Exit;
  end;
  if LoadStringsFromFile(OutFile, Lines) then
    Result := True
  else if FileExists(OutFile) then
  begin
    // An empty result file (no program matched) has no lines to load; only a missing file is a failed look.
    SetArrayLength(Lines, 0);
    Result := True;
  end
  else
    Log('running programs: could not look (no result file); going on');
  DeleteFile(OutFile);
end;

// True when a program runs from a file under Folder (given with its closing backslash).
function ProgramRunsUnder(const Folder: String): Boolean;
var
  Lines: TArrayOfString;
  I, P: Integer;
begin
  Result := False;
  if not ListRunningPaths(Lines) then
    Exit;
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    P := Pos('|', Lines[I]);
    if (P >= 2) and (CompareText(Copy(Lines[I], P + 1, Length(Folder)), Folder) = 0) then
      Result := True;
  end;
end;

// The file names of the programs that hold a file this setup replaces (EveryVersion: that the uninstaller removes), as
// `name (process N)` entries separated by ', '; '' for none.
function RunningFromInstall(EveryVersion: Boolean): String;
var
  Dir, FilesDir, Name, Path: String;
  Lines: TArrayOfString;
  I, P: Integer;
  IsProgram, IsLauncher: Boolean;
begin
  Result := '';
  Dir := ExpandConstant('{app}') + '\';
  if EveryVersion then
    FilesDir := Dir + 'runtime\'
  else
    FilesDir := Dir + 'runtime\{#AppVersion}\';
  if not ListRunningPaths(Lines) then
    Exit;
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    P := Pos('|', Lines[I]);
    if P >= 2 then
    begin
      Path := Copy(Lines[I], P + 1, Length(Lines[I]));
      Name := ExtractFileName(Path);
      // The root launcher (the agentmux.exe in the install folder), or anything under the folder whose files are touched. For setup
      // the launcher counts only when it could not be moved aside: a moved one keeps running from its renamed file (and may still
      // be reported under its old name), and nothing of it is replaced. An uninstall removes it under either name.
      IsLauncher := (CompareText(ExtractFilePath(Path), Dir) = 0) and ((CompareText(Name, 'agentmux.exe') = 0) or
        (EveryVersion and (CompareText(Copy(Name, 1, Length('agentmux.exe.old-')), 'agentmux.exe.old-') = 0)));
      IsProgram := (IsLauncher and (EveryVersion or (LauncherAside = ''))) or
        (CompareText(Copy(Path, 1, Length(FilesDir)), FilesDir) = 0);
      if IsProgram then
      begin
        if Result <> '' then
          Result := Result + ', ';
        Result := Result + Name + ' (process ' + Copy(Lines[I], 1, P - 1) + ')';
      end;
    end;
  end;
end;

// Waits (up to Patience ms) for the programs of this folder to end; what still runs, as RunningFromInstall says it.
function RunningAfterWaiting(Patience: Integer; EveryVersion: Boolean): String;
var
  Waited: Integer;
begin
  Result := RunningFromInstall(EveryVersion);
  Waited := 0;
  while (Result <> '') and (Waited < Patience) do
  begin
    Sleep(1000);
    Waited := Waited + 1000;
    Result := RunningFromInstall(EveryVersion);
  end;
end;

// The channels of the AgentMux programs that run from this version's folder, as a person would name them: "the staging
// channel", "the stable and staging channels". The programs that draw its windows carry their channel's data folder on their
// command line. "another window or channel" when none says.
function RunningChannels: String;
var
  OutFile, PsDir, Params, Names: String;
  Lines: TArrayOfString;
  I, Code, Count: Integer;
begin
  Result := 'another window or channel';
  OutFile := ExpandConstant('{tmp}\agentmux-channels.txt');
  DeleteFile(OutFile);
  PsDir := PsQuote(ExpandConstant('{app}') + '\runtime\{#AppVersion}\');
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference = ''Stop''; $d = ''' + PsDir +
    '''; $c = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($d, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { if ([string]$_.CommandLine -match ''[\\/]channels[\\/]([^\\/\x22]+)'') { $Matches[1] } } | Sort-Object -Unique); Set-Content -LiteralPath ''' +
    PsQuote(OutFile) + ''' -Value $c -Encoding UTF8"';
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Params, '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Exit;
  if (Code <> 0) or (not LoadStringsFromFile(OutFile, Lines)) then
    Exit;
  DeleteFile(OutFile);
  Names := '';
  Count := 0;
  for I := 0 to GetArrayLength(Lines) - 1 do
    if Trim(Lines[I]) <> '' then
    begin
      if Count > 0 then
        Names := Names + ' and ';
      Names := Names + Trim(Lines[I]);
      Count := Count + 1;
    end;
  if Count = 1 then
    Result := 'the ' + Names + ' channel'
  else if Count > 1 then
    Result := 'the ' + Names + ' channels';
end;

// Called at the start of ssInstall, before any file is copied. Returns only when nothing from this folder runs; otherwise the
// person cancels (or the setup is silent) and the setup stops here with the folder untouched.
procedure StopIfAgentMuxRuns;
var
  Running, Said: String;
  Patience: Integer;
begin
  Patience := 0;
  if WizardSilent then
    Patience := RunningPatienceMs;
  while True do
  begin
    Running := RunningAfterWaiting(Patience, False);
    if Running = '' then
      Exit;
    // The process ids are for the log. The person, and the updater's notice (it takes the AGENTMUX_RUNNING line), get a name.
    Log('running programs: ' + Running);
    Said := 'AgentMux is running from the same install (' + RunningChannels + ')';
    Log('AGENTMUX_RUNNING: ' + Said);
    if SuppressibleMsgBox(Said + '. Quit it (close its window, or Quit from its tray icon), then choose Retry.', mbError,
      MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
      Abort;
    Patience := 5000;
  end;
end;

// The uninstaller's own check, before it removes anything (spec section 5): it removes runtime\ as a whole, so a running
// AgentMux would lose the files that are not locked and leave the locked ones behind with no uninstaller. False leaves
// everything as it is. WizardSilent and Abort are setup's; here it is UninstallSilent and the result.
function InitializeUninstall: Boolean;
var
  Running, Said: String;
  Patience: Integer;
begin
  Result := True;
  Patience := 0;
  if UninstallSilent then
    Patience := RunningPatienceMs;
  while True do
  begin
    Running := RunningAfterWaiting(Patience, True);
    if Running = '' then
      Exit;
    Said := 'AgentMux is still running: ' + Running + '. Quit it (Quit AgentMux on its tray icon), then choose Retry.';
    Log('AGENTMUX_RUNNING: ' + Said);
    if SuppressibleMsgBox(Said, mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
    begin
      Result := False;
      Exit;
    end;
    Patience := 5000;
  end;
end;
