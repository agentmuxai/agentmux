// Included into [Code] of agentmux.iss.
//
// A setup install keeps one folder per version (runtime\<version>\), so setup never replaces a file that a running version uses.
// The one file every version shares is the root launcher, agentmux.exe, and a running executable cannot be overwritten (it can be
// renamed: MoveLauncherAside in agentmux.iss does that). When the rename is refused, copying the new launcher over the running one
// would fail with a bare "access denied", so setup looks for the program that holds it and says so: the person gets a Retry/Cancel
// box naming it; a silent setup (the in-app update) logs one `AGENTMUX_RUNNING:` line, which the updater shows, and stops with
// nothing changed.
//
// Only the root launcher counts: a host or a server in a version folder (runtime\<version>\) is not replaced by this setup. A
// program whose path Windows will not show to setup (an elevated one, when setup is not) is not seen, and setup goes on as before.

const
  // How long a silent setup waits for programs that are on their way out (the old version's host after its launcher exited).
  RunningPatienceMs = 20000;

// The file names of the programs of this folder that run now, as `name (process N)` lines, separated by ', '; '' for none.
function RunningFromInstall: String;
var
  Dir, OutFile, PsDir, PsOut, Params, Name: String;
  Lines: TArrayOfString;
  Code, I, P: Integer;
  IsProgram: Boolean;
begin
  Result := '';
  Dir := ExpandConstant('{app}') + '\';
  OutFile := ExpandConstant('{tmp}\agentmux-running.txt');
  DeleteFile(OutFile);
  PsDir := Dir;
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
  if not LoadStringsFromFile(OutFile, Lines) then
    Exit;
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    P := Pos('|', Lines[I]);
    if P >= 2 then
    begin
      Name := ExtractFileName(Copy(Lines[I], P + 1, Length(Lines[I])));
      // The root launcher only: `{app}\\agentmux.exe`, not a host or a server in a version folder.
      IsProgram := (CompareText(Name, 'agentmux.exe') = 0) and (CompareText(ExtractFilePath(Copy(Lines[I], P + 1, Length(Lines[I]))), Dir) = 0);
      if IsProgram then
      begin
        if Result <> '' then
          Result := Result + ', ';
        Result := Result + Name + ' (process ' + Copy(Lines[I], 1, P - 1) + ')';
      end;
    end;
  end;
  DeleteFile(OutFile);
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
