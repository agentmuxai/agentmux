// Included into [Code] of agentmux.iss.
//
// A setup install keeps one folder per version (runtime\<version>\), so setup never replaces a file that a running version uses.
// The one file every version shares is the root launcher, agentmux.exe, and a running executable cannot be overwritten (it can be
// renamed: MoveLauncherAside in agentmux.iss does that). When the rename is refused, copying the new launcher over the running one
// would fail with a bare "access denied", so setup looks for the program that holds it and says so: the person gets a Retry/Cancel
// box naming it; a silent setup (the in-app update) logs one `AGENTMUX_RUNNING:` line, which the updater shows, and stops with
// nothing changed.
//
// Only a program that holds a file this setup replaces counts: the root launcher (when the rename was refused) and any program in
// this version's own folder (runtime\<version>\, installed again while it runs). A host or a server in another version's folder
// is not replaced by this setup. A program whose path Windows will not show to setup (an elevated one, when setup is not) is not
// seen, and setup goes on as before.

const
  // How long a silent setup waits for programs that are on their way out (the old version's host after its launcher exited).
  RunningPatienceMs = 20000;

// The processes that run from a file under the install folder, as `<process id>|<path>` lines; False when the question could not
// be asked (setup then goes on as it did before).
function ListRunningPaths(var Lines: TArrayOfString): Boolean;
var
  OutFile, PsDir, PsOut, Params: String;
  Code: Integer;
begin
  Result := False;
  OutFile := ExpandConstant('{tmp}\agentmux-running.txt');
  DeleteFile(OutFile);
  PsDir := ExpandConstant('{app}') + '\';
  StringChangeEx(PsDir, '''', '''''', True);
  PsOut := OutFile;
  StringChangeEx(PsOut, '''', '''''', True);
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$d = ''' + PsDir +
    '''; Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($d, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { [string]$_.ProcessId + ''|'' + $_.ExecutablePath } | Set-Content -LiteralPath ''' +
    PsOut + ''' -Encoding ASCII"';
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Params, '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
  begin
    Log('running programs: could not look (code ' + IntToStr(Code) + '); going on');
    Exit;
  end;
  Result := LoadStringsFromFile(OutFile, Lines);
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

// The file names of the programs that hold a file this setup replaces, as `name (process N)` entries separated by ', '; '' for none.
function RunningFromInstall: String;
var
  Dir, VersionDir, Name, Path: String;
  Lines: TArrayOfString;
  I, P: Integer;
  IsProgram: Boolean;
begin
  Result := '';
  Dir := ExpandConstant('{app}') + '\';
  VersionDir := Dir + 'runtime\{#AppVersion}\';
  if not ListRunningPaths(Lines) then
    Exit;
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    P := Pos('|', Lines[I]);
    if P >= 2 then
    begin
      Path := Copy(Lines[I], P + 1, Length(Lines[I]));
      Name := ExtractFileName(Path);
      // The root launcher (the agentmux.exe in the install folder), or anything in this version's own folder; not another version's folder.
      // The launcher counts only when it could not be moved aside: a moved one keeps running from its renamed file (and may still
      // be reported under its old name), and nothing of it is replaced.
      IsProgram := ((LauncherAside = '') and (CompareText(Name, 'agentmux.exe') = 0) and (CompareText(ExtractFilePath(Path), Dir) = 0)) or
        (CompareText(Copy(Path, 1, Length(VersionDir)), VersionDir) = 0);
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
function RunningAfterWaiting(Patience: Integer): String;
var
  Waited: Integer;
begin
  Result := RunningFromInstall;
  Waited := 0;
  while (Result <> '') and (Waited < Patience) do
  begin
    Sleep(1000);
    Waited := Waited + 1000;
    Result := RunningFromInstall;
  end;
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
    Running := RunningAfterWaiting(Patience);
    if Running = '' then
      Exit;
    Said := 'AgentMux is running from the folder setup is installing into: ' + Running + '. It is another AgentMux window or ' +
      'channel (for example the staging build) that is still using the launcher this setup replaces. Close it, then choose Retry.';
    Log('AGENTMUX_RUNNING: ' + Said);
    if SuppressibleMsgBox(Said, mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
      Abort;
    Patience := 5000;
  end;
end;
