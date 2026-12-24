#Requires -Version 7
<#
.SYNOPSIS
  Checks that setup.exe keeps one program folder per version, so it never replaces a file that a running version uses
  (packaging/windows/agentmux.iss, running-instances.iss, prune-old-versions.iss;
  docs/specs/SPEC_RUNTIME_FOLDER_PER_VERSION_2026_12_19.md).

.DESCRIPTION
  The AgentMux channels keep their data apart but ran one program folder, so a staging build still on an older version held the
  shared files (the root launcher, libcef.dll and the other unversioned runtime files) while a stable setup replaced them, and the
  copy failed with a bare "access denied". Now each version has its own folder, runtime\<version>\, and the root launcher, the one
  file every version shares, is renamed aside when it runs.

  The check builds installers for three versions from stub portable folders, from a copy of agentmux.iss with a throwaway AppId, and
  installs them per-user into throwaway folders, with a stand-in program (a copy of ping.exe) running under the names AgentMux's
  programs have:
    1. version A is installed and its launcher and host run; setup of B exits 0, A's folder is byte-for-byte unchanged, B's folder is
       complete, the running launcher was renamed aside and the new agentmux.exe is B's;
    2. the same, but the launcher cannot be renamed aside (its aside name is taken by a folder): setup names the running launcher in
       its log (AGENTMUX_RUNNING), exits non-zero and changes nothing;
    3. a third setup removes the oldest version's folder when nothing runs from it, keeps the previous one, and leaves a folder that
       a running program uses whole;
    4. an install with the flat layout (files directly in runtime\) is migrated: the first setup leaves every flat file in place and
       installs the version folder; the next removes the flat versioned files that are older than the previous version;
    5. uninstall removes runtime\ and the launchers set aside;
    6. an install folder whose name contains a typographic apostrophe still names a launcher that cannot be renamed aside;
    7. setup of a version that is already installed whole succeeds while another channel runs it, and replaces nothing; with
       one damaged file it installs as usual, naming the running channel.
  It starts only its own stand-ins, ends them by their process ids, touches nothing but its own temp folder and one HKCU
  uninstall key it removes again. Its [Registry] section is dropped from the test copy, so a developer machine's real
  agentmux:// handler under HKCU\Software\Classes\agentmux is neither replaced nor removed.

  Needs Inno Setup 6 (ISCC.exe). Run: pwsh scripts/test-installer-running.ps1
#>
param([string]$Iscc = '')

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$winDir = Join-Path $repo 'packaging\windows'
$issPath = Join-Path $winDir 'agentmux.iss'
$vA = '0.60.29'
$vB = '0.60.30'
$vC = '0.60.31'

if (-not $Iscc) {
  $Iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
  if (-not $Iscc) {
    $Iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "${env:ProgramFiles}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") |
      Where-Object { Test-Path $_ } | Select-Object -First 1
  }
}
if (-not $Iscc) { throw 'ISCC.exe (Inno Setup 6) not found' }

$work = Join-Path ([IO.Path]::GetTempPath()) ('agentmux-running-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$appId = [guid]::NewGuid().ToString().ToUpper()
$failures = New-Object System.Collections.Generic.List[string]
$copies = New-Object System.Collections.Generic.List[string]
$installs = New-Object System.Collections.Generic.List[string]
$started = New-Object System.Collections.Generic.List[int]
$standIn = Join-Path $env:SystemRoot 'System32\PING.EXE'

function Check([bool]$ok, [string]$what) {
  if ($ok) { Write-Host "  ok   $what" } else { Write-Host "  FAIL $what"; $script:failures.Add($what) }
}

# The generated installer's copy of agentmux.iss would register agentmux:// under HKCU\Software\Classes\agentmux like a
# real install, replacing an existing handler and deleting it when its uninstaller runs (uninsdeletekey). Drop the
# whole [Registry] section from the test copy; fail loudly if the template's section changes so it cannot write it.
function Remove-ProtocolRegistration([string]$iss) {
  $out = [regex]::Replace($iss, '(?ms)^\[Registry\]\r?\n.*?(?=^\[)', '')
  if ($out -eq $iss -or $out -match 'Software\\Classes\\agentmux') {
    throw 'agentmux.iss: could not remove its [Registry] section (the test installer must not write HKCU\Software\Classes\agentmux)'
  }
  $out
}

function Add-ProtocolHandlerDump($key, [string]$path, $dump) {
  $null = $dump.AppendLine("[$path]")
  foreach ($name in $key.GetValueNames() | Sort-Object) {
    $kind = $key.GetValueKind($name)
    $value = $key.GetValue($name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $null = $dump.AppendLine("$name ($kind) = $value")
  }
  foreach ($sub in $key.GetSubKeyNames() | Sort-Object) {
    $child = $key.OpenSubKey($sub)
    try { Add-ProtocolHandlerDump $child "$path\$sub" $dump } finally { $child.Dispose() }
  }
}

# The real agentmux:// handler under HKCU\Software\Classes\agentmux, as text: the run must leave it exactly as it was
# (absent stays absent; an existing one is not replaced or removed by cleanup).
function Get-ProtocolHandler {
  $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Classes\agentmux')
  if (-not $key) { return '<absent>' }
  $dump = New-Object System.Text.StringBuilder
  try { Add-ProtocolHandlerDump $key 'Software\Classes\agentmux' $dump } finally { $key.Dispose() }
  $dump.ToString()
}

function Text([string]$path) { (Get-Content -Raw -LiteralPath $path).Trim() }

# A stand-in for the unpacked portable folder of version $v: every file says which version it is.
function New-Portable([string]$v) {
  $src = Join-Path $work "portable-$v"
  New-Item -ItemType Directory -Force -Path (Join-Path $src 'runtime\frontend') | Out-Null
  Set-Content -Path (Join-Path $src 'agentmux.exe') -Value "launcher $v"
  foreach ($n in 'libcef.dll', 'resources.pak') { Set-Content -Path (Join-Path $src "runtime\$n") -Value "cef $v" }
  Set-Content -Path (Join-Path $src "runtime\agentmux-$v.exe") -Value "host $v"
  Set-Content -Path (Join-Path $src "runtime\agentmux-srv-$v-windows.x64.exe") -Value "srv $v"
  Set-Content -Path (Join-Path $src 'runtime\agentmux-portable.marker') -Value ''
  Set-Content -Path (Join-Path $src 'runtime\frontend\index.html') -Value "frontend $v"
  $src
}

function Build-Installer([string]$v) {
  $text = Remove-ProtocolRegistration ((Get-Content -Raw $issPath).Replace('8654EA96-8EAA-4845-ADE9-352ADA712BC0', $appId))
  $copy = Join-Path $winDir 'agentmux-running-test.iss'
  if (-not $copies.Contains($copy)) { $copies.Add($copy) }
  Set-Content -Path $copy -Value $text -NoNewline
  $out = Join-Path $work "out-$v"
  $source = New-Portable $v
  $list = Join-Path $work "files-$v.txt"
  & (Join-Path $winDir 'install-file-list.ps1') -PortableDir $source -Version $v -Out $list
  & $Iscc "/DAppVersion=$v" "/DSourceDir=$source" "/DOutputDir=$out" "/DFileList=$list" $copy | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "ISCC failed for $v" }
  Join-Path $out "AgentMux-$v-x64-setup.exe"
}

function Run-Setup([string]$setup, [string]$dir, [string]$label) {
  $log = Join-Path $work "setup-$label.log"
  $watch = [Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process -FilePath $setup -ArgumentList @('/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS', "/DIR=$dir", "/LOG=$log") -Wait -PassThru
  [pscustomobject]@{ Code = $p.ExitCode; Log = $(if (Test-Path $log) { Get-Content -Raw $log } else { '' }); Seconds = $watch.Elapsed.TotalSeconds }
}

# Runs a copy of the stand-in program as `$path` and returns its process id; it ends by itself after two minutes. With a
# channel, a copy of cmd.exe that waits, with that channel's data folder on its command line as AgentMux's window programs
# have it; it ends when it is stopped.
function Start-StandIn([string]$path, [string]$channel = '') {
  New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
  if ($channel) {
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\cmd.exe') -Destination $path -Force
    $p = Start-Process -FilePath $path -ArgumentList @('/k', "rem --user-data-dir=C:\x\channels\$channel\data") -WindowStyle Hidden -PassThru
  } else {
    Copy-Item -LiteralPath $standIn -Destination $path -Force
    $p = Start-Process -FilePath $path -ArgumentList @('-n', '120', '127.0.0.1') -WindowStyle Hidden -PassThru
  }
  $script:started.Add($p.Id)
  $p.Id
}

function Stop-StandIn([int]$id) {
  Stop-Process -Id $id -Force -ErrorAction SilentlyContinue
  Wait-Process -Id $id -Timeout 10 -ErrorAction SilentlyContinue
}

# The version Inno's GetVersionNumbersString reads from a file: major.minor.build.private of its fixed file information.
function Inno-Version([string]$path) {
  $v = (Get-Item -LiteralPath $path).VersionInfo
  "$($v.FileMajorPart).$($v.FileMinorPart).$($v.FileBuildPart).$($v.FilePrivatePart)"
}

function Snapshot([string]$folder) {
  Get-ChildItem -LiteralPath $folder -Recurse -File | Sort-Object FullName |
    ForEach-Object { $_.FullName.Substring($folder.Length) + ':' + (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash } | Out-String
}

function Install-Fresh([string]$setup, [string]$label) {
  $dir = Join-Path $work "install-$label"
  $installs.Add($dir)
  $r = Run-Setup $setup $dir "$label-first"
  if ($r.Code -ne 0) { throw "the first install for $label failed ($($r.Code))" }
  $dir
}

$handlerBefore = Get-ProtocolHandler

try {
  Write-Host "work folder: $work"
  $setupA = Build-Installer $vA
  $setupB = Build-Installer $vB
  $setupC = Build-Installer $vC

  Write-Host "`n1. a running launcher and host of the old version do not stop the new one"
  $dir = Install-Fresh $setupA 'run'
  Check ((Text (Join-Path $dir "runtime\$vA\libcef.dll")) -eq "cef $vA") "A is installed in its own folder, runtime\$vA"
  # `agentmux.exe` at the root is the launcher every version shares: run a stand-in under its name, and a host from A's folder.
  Remove-Item -Force (Join-Path $dir 'agentmux.exe')
  $launcherId = Start-StandIn (Join-Path $dir 'agentmux.exe')
  $hostId = Start-StandIn (Join-Path $dir "runtime\$vA\agentmux-$vA.exe")
  $before = Snapshot (Join-Path $dir "runtime\$vA")
  $r = Run-Setup $setupB $dir 'running'
  Check ($r.Code -eq 0) "setup of B exits 0 (got $($r.Code))"
  Check ($r.Log -notmatch 'AGENTMUX_RUNNING:') 'the log has no AGENTMUX_RUNNING line'
  Check ($r.Log -notmatch 'files match') 'an ordinary upgrade does not read every file again'
  Check (Test-Path (Join-Path $dir "runtime\$vB\setup-done.txt")) 'and still leaves its completion mark'
  $hostAfter = Snapshot (Join-Path $dir "runtime\$vA")
  Check ($before -eq $hostAfter) "A's folder is byte-for-byte unchanged"
  Check ((Text (Join-Path $dir "runtime\$vB\libcef.dll")) -eq "cef $vB") "B's folder has B's files"
  Check ((Text (Join-Path $dir "runtime\$vB\frontend\index.html")) -eq "frontend $vB") "B's frontend is in B's folder"
  Check ((Text (Join-Path $dir 'agentmux.exe')) -eq "launcher $vB") 'the new root launcher is B'
  Check ((Get-ChildItem -LiteralPath $dir -Filter 'agentmux.exe.old-*').Count -eq 1) 'the running launcher was renamed aside'
  Check ($null -ne (Get-Process -Id $launcherId -ErrorAction SilentlyContinue)) 'the old launcher is still running'
  Check ($null -ne (Get-Process -Id $hostId -ErrorAction SilentlyContinue)) 'the old host is still running'
  Stop-StandIn $launcherId
  Stop-StandIn $hostId

  Write-Host "`n2. a launcher that cannot be renamed aside is named, and nothing changes"
  $dir2 = Install-Fresh $setupA 'norename'
  Remove-Item -Force (Join-Path $dir2 'agentmux.exe')
  $launcher2 = Start-StandIn (Join-Path $dir2 'agentmux.exe')
  # Its aside name is a folder, so the rename is refused: setup must name the running launcher instead.
  New-Item -ItemType Directory -Force -Path (Join-Path $dir2 ('agentmux.exe.old-' + (Inno-Version (Join-Path $dir2 'agentmux.exe')))) | Out-Null
  $before = Snapshot $dir2
  $r = Run-Setup $setupB $dir2 'norename'
  Check ($r.Code -ne 0) "setup exits non-zero (got $($r.Code))"
  Check ($r.Log -match 'AGENTMUX_RUNNING:') 'the setup log has an AGENTMUX_RUNNING line'
  Check ($r.Log -match [regex]::Escape("agentmux.exe (process $launcher2)")) 'the line names the launcher and its process'
  Check ($r.Seconds -ge 15) "a silent setup waited for it to end (took $([int]$r.Seconds) s)"
  Check (-not (Test-Path (Join-Path $dir2 "runtime\$vB"))) 'no folder of the new version was created'
  Check ($before -eq (Snapshot $dir2)) 'nothing in the install changed'
  Stop-StandIn $launcher2

  Write-Host "`n3. pruning keeps the previous version and never a folder in use"
  $dir3 = Install-Fresh $setupA 'prune'
  $r = Run-Setup $setupB $dir3 'prune-b'
  Check ($r.Code -eq 0) "setup of B exits 0 (got $($r.Code))"
  Check ((Test-Path (Join-Path $dir3 "runtime\$vA")) -and (Test-Path (Join-Path $dir3 "runtime\$vB"))) 'the previous version and this one are kept'
  # A host running from A's folder: C's setup must leave A whole.
  $hostA = Start-StandIn (Join-Path $dir3 "runtime\$vA\agentmux-$vA.exe")
  $r = Run-Setup $setupC $dir3 'prune-c-held'
  Check ($r.Code -eq 0) "setup of C exits 0 with A in use (got $($r.Code))"
  Check ((Text (Join-Path $dir3 "runtime\$vA\libcef.dll")) -eq "cef $vA") "A's folder in use is left whole"
  Check ((Test-Path (Join-Path $dir3 "runtime\$vB")) -and (Test-Path (Join-Path $dir3 "runtime\$vC"))) 'B and C are kept'
  Stop-StandIn $hostA
  $r = Run-Setup $setupC $dir3 'prune-c-free'
  Check ($r.Code -eq 0) "setup of C again exits 0 (got $($r.Code))"
  Check (-not (Test-Path (Join-Path $dir3 "runtime\$vA"))) "A's folder goes once nothing runs from it"
  Check (-not (Test-Path (Join-Path $dir3 "runtime\$vA.pruning"))) 'no half-removed folder is left'
  Check ((Test-Path (Join-Path $dir3 "runtime\$vB")) -and (Test-Path (Join-Path $dir3 "runtime\$vC"))) 'the previous version and this one stay'

  Write-Host "`n4. an install with the flat layout is migrated"
  $dir4 = Join-Path $work 'install-flat'
  $installs.Add($dir4)
  $flat = Join-Path $dir4 'runtime'
  New-Item -ItemType Directory -Force -Path (Join-Path $flat 'frontend') | Out-Null
  foreach ($v in '0.60.27', '0.60.28') {
    foreach ($n in "agentmux-$v.exe", "agentmux-srv-$v-windows.x64.exe") { Set-Content -Path (Join-Path $flat $n) -Value "flat $v" }
  }
  Set-Content -Path (Join-Path $flat 'libcef.dll') -Value 'flat cef'
  Set-Content -Path (Join-Path $flat 'frontend\index.html') -Value 'flat frontend'
  Set-Content -Path (Join-Path $dir4 'agentmux.exe') -Value 'flat launcher'
  $r = Run-Setup $setupA $dir4 'flat-a'
  Check ($r.Code -eq 0) "the first setup of the new layout exits 0 (got $($r.Code))"
  Check ((Text (Join-Path $flat 'libcef.dll')) -eq 'flat cef') 'the flat shared file is untouched'
  Check ((Text (Join-Path $flat 'frontend\index.html')) -eq 'flat frontend') 'the flat frontend is untouched'
  Check (Test-Path (Join-Path $flat 'agentmux-0.60.28.exe')) 'the flat previous version (the way back) stays'
  Check (-not (Test-Path (Join-Path $flat 'agentmux-0.60.27.exe'))) 'the older flat version goes'
  Check ((Text (Join-Path $flat "$vA\libcef.dll")) -eq "cef $vA") "A is installed in its own folder, runtime\$vA"
  # The old launcher's hand-off script (which setup cannot change) looks for the host at the flat path: a link to it is left there.
  Check (Test-Path (Join-Path $flat "agentmux-$vA.exe")) 'the host of the new version is also at the flat path (a link, for the old launcher check)'
  $r = Run-Setup $setupB $dir4 'flat-b'
  Check ($r.Code -eq 0) "the next setup exits 0 (got $($r.Code))"
  Check (-not (Test-Path (Join-Path $flat 'agentmux-0.60.28.exe'))) 'the flat versioned files go once the previous version is a folder'
  Check ((Test-Path (Join-Path $flat $vA)) -and (Test-Path (Join-Path $flat $vB))) 'the previous version and this one are folders'

  Write-Host "`n5. a second channel asks for the version the first one installed and runs: setup succeeds and replaces nothing"
  $dir5 = Install-Fresh $setupB 'same'
  # A program of this version's folder that is none of its files, as the first channel's window.
  $other = Start-StandIn (Join-Path $dir5 "runtime\$vB\stand-in.exe") 'stable'
  $launcherWritten = (Get-Item -LiteralPath (Join-Path $dir5 'agentmux.exe')).LastWriteTimeUtc
  $done = Join-Path $dir5 "runtime\$vB\setup-done.txt"
  Check (Test-Path $done) 'a finished setup leaves its completion mark'
  $before = Snapshot (Join-Path $dir5 'runtime')
  $r = Run-Setup $setupB $dir5 'same'
  Check ($r.Code -eq 0) "setup exits 0 (got $($r.Code))"
  Check ($r.Log -match 'already here whole') 'the log says the version is already here whole'
  Check ($r.Log -notmatch 'AGENTMUX_RUNNING:') 'the log has no AGENTMUX_RUNNING line'
  Check ($before -eq (Snapshot (Join-Path $dir5 'runtime'))) 'no program file changed'
  Check ($launcherWritten -eq (Get-Item -LiteralPath (Join-Path $dir5 'agentmux.exe')).LastWriteTimeUtc) 'the root launcher was not written'
  Check ((Get-ChildItem -LiteralPath $dir5 -Filter 'agentmux.exe.old-*' -ErrorAction SilentlyContinue).Count -eq 0) 'the launcher was not moved aside'
  Check ($null -ne (Get-Process -Id $other -ErrorAction SilentlyContinue)) 'the first channel is still running'

  Write-Host "`n5b. the same with a damaged folder: setup installs, so it names the running channel and changes nothing"
  Set-Content -Path (Join-Path $dir5 "runtime\$vB\libcef.dll") -Value 'damaged'
  $doneAt = (Get-Item -LiteralPath $done).LastWriteTimeUtc
  $before = Snapshot (Join-Path $dir5 'runtime')
  $r = Run-Setup $setupB $dir5 'damaged'
  Check ($r.Code -ne 0) "setup exits non-zero (got $($r.Code))"
  Check ($r.Log -match 'libcef\.dll is missing or differs') 'the log names the file that differs'
  Check ($r.Log -match [regex]::Escape('AGENTMUX_RUNNING: AgentMux is running from the same install (the stable channel)')) 'the line names the channel, not a process id'
  Check ($r.Log -match [regex]::Escape("stand-in.exe (process $other)")) 'the log still lists the process'
  Check ((Text (Join-Path $dir5 'agentmux.exe')) -eq "launcher $vB") 'the root launcher is as it was'
  Check ($r.Log -match 'launcher: put back') 'the launcher moved to try it is put back, so shortcuts work while setup waits'
  Check ($doneAt -eq (Get-Item -LiteralPath $done).LastWriteTimeUtc) 'a refused setup leaves the completion mark as it was'
  Check ($before -eq (Snapshot (Join-Path $dir5 'runtime'))) 'nothing in the version folders changed'
  Stop-StandIn $other
  $r = Run-Setup $setupB $dir5 'damaged-free'
  Check ($r.Code -eq 0) "once it is closed setup exits 0 (got $($r.Code))"
  Check ((Text (Join-Path $dir5 "runtime\$vB\libcef.dll")) -eq "cef $vB") 'the damaged file is repaired'
  Check ((Get-Item -LiteralPath $done).LastWriteTimeUtc -gt $doneAt) 'the repair writes the completion mark again'
  Check ($r.Log -match 'files match') 'a repair is checked before it is marked'

  Write-Host "`n6. an install folder with a typographic apostrophe still names a launcher that cannot be renamed aside"
  $typo = [string][char]0x2019
  $dirT = Install-Fresh $setupA "O${typo}Neil"
  Remove-Item -Force (Join-Path $dirT 'agentmux.exe')
  $launcherT = Start-StandIn (Join-Path $dirT 'agentmux.exe')
  New-Item -ItemType Directory -Force -Path (Join-Path $dirT ('agentmux.exe.old-' + (Inno-Version (Join-Path $dirT 'agentmux.exe')))) | Out-Null
  $r = Run-Setup $setupB $dirT 'typo'
  Check ($r.Code -ne 0) "setup exits non-zero (got $($r.Code))"
  Check ($r.Log -match 'AGENTMUX_RUNNING:') 'the setup log has an AGENTMUX_RUNNING line'
  Check ($r.Log -notmatch 'could not look') 'the process query ran (no could-not-look line)'
  Check ($r.Log -match [regex]::Escape("agentmux.exe (process $launcherT)")) 'the line names the launcher and its process'
  Stop-StandIn $launcherT

  Write-Host "`n7. uninstall with AgentMux running names it and removes nothing; then removes runtime\ and the launchers set aside"
  $un = Join-Path $dir 'unins000.exe'
  Check (Test-Path $un) 'the uninstaller is there'
  # A launcher and a host of the older version folder: every version counts for an uninstall.
  Remove-Item -Force (Join-Path $dir 'agentmux.exe')
  $launcher7 = Start-StandIn (Join-Path $dir 'agentmux.exe')
  $host7 = Start-StandIn (Join-Path $dir "runtime\$vA\agentmux-$vA.exe")
  $before = Snapshot $dir
  $unLog = Join-Path $work 'uninstall-running.log'
  Start-Process -FilePath $un -ArgumentList @('/VERYSILENT', '/SUPPRESSMSGBOXES', "/LOG=$unLog") -Wait | Out-Null
  Start-Sleep -Seconds 3
  $said = if (Test-Path $unLog) { Get-Content -Raw $unLog } else { '' }
  Check ($said -match [regex]::Escape("agentmux.exe (process $launcher7)")) 'the uninstaller names the running launcher'
  Check ($said -match [regex]::Escape("agentmux-$vA.exe (process $host7)")) 'it names a host of another version'
  Check ($before -eq (Snapshot $dir)) 'nothing in the install changed'
  Stop-StandIn $launcher7
  Stop-StandIn $host7
  Start-Process -FilePath $un -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES' -Wait | Out-Null
  Start-Sleep -Seconds 3
  Check (-not (Test-Path (Join-Path $dir 'runtime'))) 'runtime\ is gone'
  Check ((Get-ChildItem -LiteralPath $dir -Filter 'agentmux.exe.old-*' -ErrorAction SilentlyContinue).Count -eq 0) 'no launcher set aside is left'
}
finally {
  foreach ($id in $started) { Stop-StandIn $id }
  foreach ($d in $installs) {
    $u = Join-Path $d 'unins000.exe'
    if (Test-Path $u) { Start-Process -FilePath $u -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES' -Wait | Out-Null }
  }
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{$appId}_is1"
  foreach ($c in $copies) { Remove-Item -Force -ErrorAction SilentlyContinue $c }
  Start-Sleep -Seconds 2
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $work
  Check ((Get-ProtocolHandler) -eq $handlerBefore) 'HKCU\Software\Classes\agentmux is unchanged after the run'
}

if ($failures.Count -gt 0) {
  Write-Host "`n$($failures.Count) check(s) failed"
  exit 1
}
Write-Host "`nall checks passed"
