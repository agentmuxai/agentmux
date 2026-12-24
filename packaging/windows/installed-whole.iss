// Included into [Code] of agentmux.iss.
//
// The version this setup installs may already be there: the AgentMux channels keep their data apart and share one program folder,
// so a second channel asks for a version the first one installed and is running. Setup carries the list of the program files it
// installs with their SHA-256 (install-files.txt, made by install-file-list.ps1; it is inside setup.exe and never installed).
// When every listed file is on disk with that hash, setup replaces no program file, moves no launcher aside and has nothing to
// stop for: it ends successfully, and the updater that ran it starts this version for its channel. That holds for an updater of
// any version, because it only reads setup's exit code and the files. Anything missing or different goes the ordinary way.

// True when every listed file is on disk with its hash. False when one is not, and when that can't be told (no list in this
// setup, or it can't be read).
function ListedFilesMatch: Boolean;
#ifdef FileList
var
  Lines: TArrayOfString;
  I, P, Listed: Integer;
  App, Want, Path: String;
#endif
begin
  Result := False;
#ifdef FileList
  App := ExpandConstant('{app}') + '\';
  try
    ExtractTemporaryFile('install-files.txt');
    if not LoadStringsFromFile(ExpandConstant('{tmp}\install-files.txt'), Lines) then
    begin
      Log('installed: could not read the file list');
      Exit;
    end;
    Listed := 0;
    for I := 0 to GetArrayLength(Lines) - 1 do
    begin
      P := Pos('|', Lines[I]);
      if P = 0 then
        Continue;
      Want := Copy(Lines[I], 1, P - 1);
      Path := Copy(Lines[I], P + 1, Length(Lines[I]));
      if (not FileExists(App + Path)) or (CompareText(GetSHA256OfFile(App + Path), Want) <> 0) then
      begin
        Log('installed: ' + Path + ' is missing or differs');
        Exit;
      end;
      Listed := Listed + 1;
    end;
    Result := Listed > 0;
    if Result then
      Log('installed: ' + IntToStr(Listed) + ' files match');
  except
    Log('installed: could not check (' + GetExceptionMessage + ')');
  end;
#endif
end;

function InstalledWhole: Boolean;
begin
  Result := False;
  // Nothing of this version here (the ordinary upgrade): no file is read.
  if not FileExists(ExpandConstant('{app}') + '\runtime\{#AppVersion}\agentmux-{#AppVersion}.exe') then
    Exit;
  Result := ListedFilesMatch;
  if Result then
    Log('installed: {#AppVersion} is already here whole; no program file is replaced');
end;
