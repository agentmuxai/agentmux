#Requires -Version 7
<#
.SYNOPSIS
  Checks that setup.exe stops, naming the program, when an AgentMux still runs from the install folder
  (packaging/windows/running-instances.iss), and that nothing else stops it.

.DESCRIPTION
  The channels keep their data apart but run one program folder, so a staging build still on an older version holds the shared
  files (the root launcher, libcef.dll and the other unversioned runtime files) while a stable setup replaces them, and the copy
  failed with a bare "access denied". The check builds the installer from a stub portable folder from a copy of agentmux.iss with
  a throwaway AppId, and installs it per-user into throwaway folders, with a stand-in program (a copy of ping.exe) running under
  the names AgentMux's programs have:
    1. a stand-in for the root launcher and for a host, running from the install folder: setup (silent) exits non-zero, its
       log carries one AGENTMUX_RUNNING line naming both, and nothing in the folder was changed;
    2. the same install once those programs have ended: setup passes and installs the new files;
    3. a stand-in for the server (agentmux-srv-...), which holds none of the shared files, does not stop setup;
    4. a program with a host's name that runs from another folder does not stop setup;
    5. an install folder whose name contains a typographic apostrophe still stops setup for a running launcher.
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
$version = '0.60.31'
$previous = '0.60.28'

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

# A stand-in for the unpacked portable folder: just the files the installer names.
$src = Join-Path $work 'portable'
New-Item -ItemType Directory -Force -Path (Join-Path $src 'runtime\frontend') | Out-Null
Set-Content -Path (Join-Path $src 'agentmux.exe') -Value 'new launcher'
foreach ($n in 'libcef.dll', "agentmux-$version.exe", "agentmux-srv-$version-windows.x64.exe") {
  Set-Content -Path (Join-Path $src "runtime\$n") -Value 'new'
}
Set-Content -Path (Join-Path $src 'runtime\frontend\index.html') -Value 'new'

function Build-Installer {
  $text = Remove-ProtocolRegistration ((Get-Content -Raw $issPath).Replace('8654EA96-8EAA-4845-ADE9-352ADA712BC0', $appId))
  $copy = Join-Path $winDir 'agentmux-running-test.iss'
  $copies.Add($copy)
  Set-Content -Path $copy -Value $text -NoNewline
  $out = Join-Path $work 'out'
  & $Iscc "/DAppVersion=$version" "/DSourceDir=$src" "/DOutputDir=$out" $copy | Out-Null
  if ($LASTEXITCODE -ne 0) { throw 'ISCC failed' }
  Join-Path $out "AgentMux-$version-x64-setup.exe"
}

# An install of the previous version: the shared files carry old contents, so a replaced one is seen.
function Seed-Install([string]$label) {
  $dir = Join-Path $work "install-$label"
  $runtime = Join-Path $dir 'runtime'
  New-Item -ItemType Directory -Force -Path (Join-Path $runtime 'frontend') | Out-Null
  Set-Content -Path (Join-Path $runtime 'libcef.dll') -Value 'old'
  Set-Content -Path (Join-Path $runtime 'frontend\index.html') -Value 'old'
  $script:installs.Add($dir)
  $dir
}

# Runs a copy of the stand-in program as `$path` and returns its process id; it ends by itself after two minutes.
function Start-StandIn([string]$path) {
  New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
  Copy-Item -LiteralPath $standIn -Destination $path -Force
  $p = Start-Process -FilePath $path -ArgumentList @('-n', '120', '127.0.0.1') -WindowStyle Hidden -PassThru
  $script:started.Add($p.Id)
  $p.Id
}

function Stop-StandIn([int]$id) {
  Stop-Process -Id $id -Force -ErrorAction SilentlyContinue
  Wait-Process -Id $id -Timeout 10 -ErrorAction SilentlyContinue
}

function Run-Setup([string]$setup, [string]$dir, [string]$label) {
  $log = Join-Path $work "setup-$label.log"
  $watch = [Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process -FilePath $setup -ArgumentList @('/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS', "/DIR=$dir", "/LOG=$log") -Wait -PassThru
  [pscustomobject]@{ Code = $p.ExitCode; Log = $(if (Test-Path $log) { Get-Content -Raw $log } else { '' }); Seconds = $watch.Elapsed.TotalSeconds }
}

$handlerBefore = Get-ProtocolHandler

try {
  Write-Host "work folder: $work"
  $setup = Build-Installer

  Write-Host "`n1. the root launcher and a host run from the install folder"
  $dir = Seed-Install 'blocked'
  # `agentmux.exe` at the root is the launcher setup is about to replace.
  $launcherId = Start-StandIn (Join-Path $dir 'agentmux.exe')
  $hostId = Start-StandIn (Join-Path $dir "runtime\agentmux-$previous.exe")
  $r = Run-Setup $setup $dir 'blocked'
  Check ($r.Code -ne 0) "setup exits non-zero (got $($r.Code))"
  Check ($r.Log -match 'AGENTMUX_RUNNING:') 'the setup log has an AGENTMUX_RUNNING line'
  Check ($r.Log -notmatch 'could not look') 'the process query ran (no could-not-look line)'
  Check ($r.Log -match [regex]::Escape("agentmux.exe (process $launcherId)")) 'the line names the launcher and its process'
  Check ($r.Log -match [regex]::Escape("agentmux-$previous.exe (process $hostId)")) 'the line names the host and its process'
  Check ($r.Seconds -ge 15) "a silent setup waited for them to end (took $([int]$r.Seconds) s)"
  Check ((Get-Content -Raw (Join-Path $dir 'runtime\libcef.dll')).Trim() -eq 'old') 'a shared file is unchanged'
  Check ((Get-Content -Raw (Join-Path $dir 'runtime\frontend\index.html')).Trim() -eq 'old') 'the frontend is unchanged'
  Check (-not (Test-Path (Join-Path $dir "runtime\agentmux-$version.exe"))) 'no file of the new version was copied'

  Write-Host "`n2. the same install once those programs have ended"
  Stop-StandIn $launcherId
  Stop-StandIn $hostId
  $r = Run-Setup $setup $dir 'ended'
  Check ($r.Code -eq 0) "setup exits 0 (got $($r.Code))"
  Check (Test-Path (Join-Path $dir "runtime\agentmux-$version.exe")) 'the new host is installed'
  Check ((Get-Content -Raw (Join-Path $dir 'runtime\libcef.dll')).Trim() -eq 'new') 'the shared file is replaced'
  Check ((Get-Content -Raw (Join-Path $dir 'runtime\frontend\index.html')).Trim() -eq 'new') 'the frontend is the new version'
  Check ($r.Log -notmatch 'AGENTMUX_RUNNING:') 'the log has no AGENTMUX_RUNNING line'
  Check ($r.Log -notmatch 'could not look') 'the process query ran (no could-not-look line)'

  Write-Host "`n3. a running server does not stop setup (it holds no shared file)"
  $dirSrv = Seed-Install 'server'
  $srvId = Start-StandIn (Join-Path $dirSrv "runtime\agentmux-srv-$previous-windows.x64.exe")
  $r = Run-Setup $setup $dirSrv 'server'
  Check ($r.Code -eq 0) "setup exits 0 (got $($r.Code))"
  Check ($r.Log -notmatch 'AGENTMUX_RUNNING:') 'the log has no AGENTMUX_RUNNING line'
  Check ($r.Log -notmatch 'could not look') 'the process query ran (no could-not-look line)'
  Stop-StandIn $srvId

  Write-Host "`n4. a program with a host's name that runs from another folder does not stop setup"
  $dirOther = Seed-Install 'other'
  $otherId = Start-StandIn (Join-Path $work "elsewhere\agentmux-$previous.exe")
  $r = Run-Setup $setup $dirOther 'other'
  Check ($r.Code -eq 0) "setup exits 0 (got $($r.Code))"
  Check ($r.Log -notmatch 'AGENTMUX_RUNNING:') 'the log has no AGENTMUX_RUNNING line'
  Check ($r.Log -notmatch 'could not look') 'the process query ran (no could-not-look line)'
  Stop-StandIn $otherId

  Write-Host "`n5. an install folder with a typographic apostrophe stops setup for a running launcher"
  $typo = [string][char]0x2019
  $dirTypo = Seed-Install "O${typo}Neil"
  $typoLauncherId = Start-StandIn (Join-Path $dirTypo 'agentmux.exe')
  $r = Run-Setup $setup $dirTypo 'typo'
  Check ($r.Code -ne 0) "setup exits non-zero (got $($r.Code))"
  Check ($r.Log -match 'AGENTMUX_RUNNING:') 'the setup log has an AGENTMUX_RUNNING line'
  Check ($r.Log -notmatch 'could not look') 'the process query ran (no could-not-look line)'
  Check ($r.Log -match [regex]::Escape("agentmux.exe (process $typoLauncherId)")) 'the line names the launcher and its process'
  Check ((Get-Content -Raw (Join-Path $dirTypo 'runtime\libcef.dll')).Trim() -eq 'old') 'a shared file is unchanged'
  Stop-StandIn $typoLauncherId
}
finally {
  foreach ($id in $started) { Stop-StandIn $id }
  foreach ($dir in $installs) {
    $un = Join-Path $dir 'unins000.exe'
    if (Test-Path $un) { Start-Process -FilePath $un -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES' -Wait | Out-Null }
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
