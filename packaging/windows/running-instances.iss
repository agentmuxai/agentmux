// Included into [Code] of agentmux.iss.
//
// Setup replaces files that every version shares: the root launcher agentmux.exe and the runtime\ files whose names carry no
// version (libcef.dll, the .pak files, the other CEF libraries). The AgentMux channels keep their data apart, but they run
// from this one program folder, so a staging build still running an older version holds those files open while a stable
// setup tries to replace them, and Windows answers the copy with a bare "access denied". After Windows' own Restart Manager
// has had its turn (it closes what it can), and before anything is copied, setup looks for programs that still run from this
// folder and say so: the person gets a Retry/Cancel box naming them; a silent setup (the in-app update) logs one
// `AGENTMUX_RUNNING:` line, which the updater shows, and stops with nothing changed.
//
// Only a program that can hold a shared file counts: the root launcher and the host (agentmux-<version>.exe, which also runs
// the CEF subprocesses). The server (agentmux-srv-...) loads none of the shared files, and its own name carries the version,
// so setup never replaces it and it does not block. A program whose path Windows will not show to setup (an elevated one,
// when setup is not) is not seen, and setup goes on as it did before.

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

// The file names of the programs of this folder that run now, as `name (process N)` lines, separated by ', '; '' for none.
function RunningFromInstall: String;
var
  Dir, OutFile, PsDir, PsOut, Params, Name, Digit: String;
  Lines: TArrayOfString;
  Code, I, P: Integer;
  IsProgram, Started: Boolean;
begin
  Result := '';
  Dir := ExpandConstant('{app}') + '\';
  OutFile := ExpandConstant('{tmp}\agentmux-running.txt');
  DeleteFile(OutFile);
  PsDir := PsQuote(Dir);
  PsOut := PsQuote(OutFile);
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference = ''Stop''; $d = ''' + PsDir +
    '''; $p = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($d, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { [string]$_.ProcessId + ''|'' + $_.ExecutablePath }); Set-Content -LiteralPath ''' +
    PsOut + ''' -Value $p -Encoding ASCII"';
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
  if not LoadStringsFromFile(OutFile, Lines) then
  begin
    // An empty result file (no program matched) has no lines to load; only a missing file is a failed look.
    if not FileExists(OutFile) then
      Log('running programs: could not look (no result file); going on');
    Exit;
  end;
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    P := Pos('|', Lines[I]);
    if P >= 2 then
    begin
      Name := ExtractFileName(Copy(Lines[I], P + 1, Length(Lines[I])));
      // The root launcher, or a host: agentmux.exe, agentmux-<digit...>.exe. Not the server, not a helper.
      Digit := Copy(Name, 10, 1);
      IsProgram := CompareText(Name, 'agentmux.exe') = 0;
      if (not IsProgram) and (CompareText(Copy(Name, 1, 9), 'agentmux-') = 0) and (Digit >= '0') and (Digit <= '9') then
        IsProgram := True;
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
      'channel (for example the staging build) that is still using files this setup replaces. Close it, then choose Retry.';
    Log('AGENTMUX_RUNNING: ' + Said);
    if SuppressibleMsgBox(Said, mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
      Abort;
    Patience := 5000;
  end;
end;
