#Requires -Version 7
<#
.SYNOPSIS
  Checks what setup.exe removes from runtime\ when it upgrades an install (packaging/windows/prune-old-versions.iss).

.DESCRIPTION
  An all-users install cannot be run without a UAC prompt, and setup runs the same post-install step for it as for a
  per-user one, so the check builds the installer from a stub portable folder from a copy of agentmux.iss with a
  throwaway AppId, and installs it per-user into a throwaway folder over an old install:
    1. versions older than the previous one are removed (their .exe, .dll and srv .exe); the previous version, the
       version installed, a newer one and every other file stay; a file that is in use is skipped without failing setup;
    2. nothing outside runtime\ is touched (data, channels\...\versions\<v>), and the frontend of an earlier version goes;
    3. a setup that aborts while installing the frontend leaves the old frontend in place;
    4. a setup whose old frontend cannot be moved aside copies the new files over it;
    5. a setup whose frontend swap fails exits non-zero with the old frontend still in place;
    6. a second setup, with nothing held open, removes the file that was skipped the first time.
  It touches nothing but its own temp folder and one HKCU uninstall key it removes again. Its [Registry] section is
  dropped from the test copy, so a developer machine's real agentmux:// handler under HKCU\Software\Classes\agentmux
  is neither replaced nor removed.

  Needs Inno Setup 6 (ISCC.exe). Run: pwsh scripts/test-installer-prune.ps1
#>
param([string]$Iscc = '')

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$winDir = Join-Path $repo 'packaging\windows'
$issPath = Join-Path $winDir 'agentmux.iss'
$version = '0.60.31'

if (-not $Iscc) {
  $Iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
  if (-not $Iscc) {
    $Iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "${env:ProgramFiles}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") |
      Where-Object { Test-Path $_ } | Select-Object -First 1
  }
}
if (-not $Iscc) { throw 'ISCC.exe (Inno Setup 6) not found' }

$work = Join-Path ([IO.Path]::GetTempPath()) ('agentmux-prune-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$appId = [guid]::NewGuid().ToString().ToUpper()
$failures = New-Object System.Collections.Generic.List[string]
$copies = New-Object System.Collections.Generic.List[string]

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
New-Item -ItemType Directory -Force -Path (Join-Path $src 'runtime') | Out-Null
Set-Content -Path (Join-Path $src 'agentmux.exe') -Value 'stub'
foreach ($n in 'libcef.dll', 'agentmux-cef.exe', "agentmux-$version.exe", "agentmux-$version.dll", "agentmux-srv-$version-windows.x64.exe") {
  Set-Content -Path (Join-Path $src "runtime\$n") -Value 'stub'
}

# The frontend: this version's bundle, and (in the installs) an earlier version's that setup must remove.
New-Item -ItemType Directory -Force -Path (Join-Path $src 'runtime\frontend\assets') | Out-Null
Set-Content -Path (Join-Path $src 'runtime\frontend\index.html') -Value 'new'
Set-Content -Path (Join-Path $src 'runtime\frontend\assets\index-NEWHASH.js') -Value 'new'

function Versioned([string]$v) { @("agentmux-$v.exe", "agentmux-$v.dll", "agentmux-srv-$v-windows.x64.exe") }

# What a long-lived install holds before this setup runs. 0.60.9 vs 0.60.10 pins the numeric order; 0.61.0 is newer
# than the version being installed (a downgrade keeps it); the rest are files the prune must never name.
$old = '0.60.9', '0.60.10', '0.60.28', '0.60.29'
$previous = '0.60.30'
$newer = '0.61.0'
$others = 'libcef.dll', 'agentmux-cef.exe', 'agentmux-0.60.28.txt', 'agentmux-srv-0.60.29-linux.x64'
$locked = 'agentmux-srv-0.60.28-windows.x64.exe'
# Files beside runtime\ that carry a versioned name or are data: the prune reads runtime\ only.
$outside = 'data\settings.json', 'channels\stable\versions\0.60.10\data\agentmux-0.60.10.exe', 'runtime\sub\agentmux-0.60.9.exe'

function Build-Installer([string]$label) {
  $text = Remove-ProtocolRegistration ((Get-Content -Raw $issPath).Replace('8654EA96-8EAA-4845-ADE9-352ADA712BC0', $appId))
  $copy = Join-Path $winDir ("agentmux-prune-test-$label.iss")
  $copies.Add($copy)
  Set-Content -Path $copy -Value $text -NoNewline
  $out = Join-Path $work "out-$label"
  & $Iscc "/DAppVersion=$version" "/DSourceDir=$src" "/DOutputDir=$out" $copy | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "ISCC failed for $label" }
  Join-Path $out "AgentMux-$version-x64-setup.exe"
}

# Seeds a long-lived install folder: earlier versions' files, other files, data that is not runtime\, an old frontend.
function Seed-Install([string]$label, [bool]$stale = $false) {
  $dir = Join-Path $work "install-$label"
  $runtime = Join-Path $dir 'runtime'
  New-Item -ItemType Directory -Force -Path $runtime | Out-Null
  foreach ($v in $old + $previous + $newer) { foreach ($n in Versioned $v) { Set-Content -Path (Join-Path $runtime $n) -Value 'old' } }
  foreach ($n in $others) { Set-Content -Path (Join-Path $runtime $n) -Value 'other' }
  New-Item -ItemType Directory -Force -Path (Join-Path $runtime 'frontend\assets') | Out-Null
  Set-Content -Path (Join-Path $runtime 'frontend\index.html') -Value 'old'
  Set-Content -Path (Join-Path $runtime 'frontend\assets\index-OLDHASH.js') -Value 'old'
  if ($stale) {
    New-Item -ItemType Directory -Force -Path (Join-Path $runtime 'frontend.next') | Out-Null
    Set-Content -Path (Join-Path $runtime 'frontend.next\stale.txt') -Value 'stale'
    New-Item -ItemType Directory -Force -Path (Join-Path $runtime 'frontend.old') | Out-Null
    Set-Content -Path (Join-Path $runtime 'frontend.old\stale.txt') -Value 'stale'
  }
  foreach ($f in $outside) {
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent (Join-Path $dir $f)) | Out-Null
    Set-Content -Path (Join-Path $dir $f) -Value 'data'
  }
  $dir
}

function Run-Setup([string]$setup, [string]$dir, [string]$label, [bool]$lockOne) {
  $runtime = Join-Path $dir 'runtime'
  $hold = $null
  if ($lockOne) { $hold = [IO.File]::Open((Join-Path $runtime $locked), 'Open', 'Read', 'None') }
  try {
    $log = Join-Path $work "setup-$label.log"
    $p = Start-Process -FilePath $setup -ArgumentList @('/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS', "/DIR=$dir", "/LOG=$log") -Wait -PassThru
    Check ($p.ExitCode -eq 0) "${label}: setup exits 0 (got $($p.ExitCode))"
  } finally {
    if ($hold) { $hold.Dispose() }
  }
}

function Present([string]$dir, [string]$name) { Test-Path (Join-Path $dir "runtime\$name") }

function Run-SetupExpectFailure([string]$setup, [string]$dir, [string]$label) {
  $log = Join-Path $work "setup-$label.log"
  $p = Start-Process -FilePath $setup -ArgumentList @('/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS', "/DIR=$dir", "/LOG=$log") -Wait -PassThru
  Check ($p.ExitCode -ne 0) "${label}: setup exits non-zero when the frontend cannot be installed (got $($p.ExitCode))"
}

# After any install: the earlier version's bundle is gone, this version's frontend is whole, and the other runtime files stay.
function Check-Frontend([string]$dir, [string]$label) {
  Check (-not (Present $dir 'frontend\assets\index-OLDHASH.js')) "${label}: an earlier version's frontend bundle is removed"
  Check (Present $dir 'frontend\assets\index-NEWHASH.js') "${label}: this version's frontend bundle is installed"
  Check ((Get-Content -Raw (Join-Path $dir 'runtime\frontend\index.html')).Trim() -eq 'new') "${label}: index.html is this version's"
  Check (-not (Present $dir 'frontend.next')) "${label}: no frontend.next is left"
  Check (-not (Present $dir 'frontend.old')) "${label}: no frontend.old is left"
}

$handlerBefore = Get-ProtocolHandler

try {
  Write-Host "work folder: $work"
  $setup = Build-Installer 'prune'
  $dir = Seed-Install 'prune' $true

  Write-Host "`n1. per-user upgrade, one old file held open"
  Run-Setup $setup $dir 'upgrade' $true
  foreach ($v in $old) {
    foreach ($n in Versioned $v) {
      if ($n -eq $locked) { Check (Present $dir $n) "$n is skipped while in use" } else { Check (-not (Present $dir $n)) "$n is removed" }
    }
  }
  foreach ($n in (Versioned $previous) + (Versioned $newer) + (Versioned $version) + $others) { Check (Present $dir $n) "$n is untouched" }
  foreach ($f in $outside) { Check (Test-Path (Join-Path $dir $f)) "$f is untouched" }
  Check-Frontend $dir 'upgrade'
  Check ((Get-Content -Raw (Join-Path $work 'setup-upgrade.log')) -match 'old versions: removed 11 files') 'setup log says 11 files removed (4 old versions x 3 files, minus the one held open)'

  Write-Host "`n2. setup again, nothing held open"
  Run-Setup $setup $dir 'again' $false
  Check (-not (Present $dir $locked)) "$locked is removed once it is free"
  foreach ($n in (Versioned $previous) + (Versioned $newer) + (Versioned $version) + $others) { Check (Present $dir $n) "$n is still untouched" }
  foreach ($f in $outside) { Check (Test-Path (Join-Path $dir $f)) "$f is still untouched" }
  Check ((Get-Content -Raw (Join-Path $work 'setup-again.log')) -match 'old versions: removed 1 files') 'setup log says 1 file removed'

  Write-Host "`n3. setup aborts while installing the frontend"
  $abortDir = Seed-Install 'abort' $false
  Set-Content -Path (Join-Path $abortDir 'runtime\frontend.next') -Value 'blocks the new frontend folder'
  Run-SetupExpectFailure $setup $abortDir 'abort'
  Check (Test-Path (Join-Path $abortDir 'runtime\frontend\index.html')) 'abort: the old frontend index.html is still there'
  Check ((Get-Content -Raw (Join-Path $abortDir 'runtime\frontend\index.html')).Trim() -eq 'old') "abort: index.html is still the old version's"
  Check (Test-Path (Join-Path $abortDir 'runtime\frontend\assets\index-OLDHASH.js')) 'abort: the old frontend bundle is still there'

  Write-Host "`n4. setup copies over the old frontend when it cannot be moved aside"
  $fallbackDir = Seed-Install 'fallback' $false
  New-Item -ItemType Directory -Force -Path (Join-Path $fallbackDir 'runtime\frontend.old') | Out-Null
  $blockFile = Join-Path $fallbackDir 'runtime\frontend.old\locked.txt'
  Set-Content -Path $blockFile -Value 'locked'
  $hold = [IO.File]::Open($blockFile, 'Open', 'Read', 'None')
  try { Run-Setup $setup $fallbackDir 'fallback' $false } finally { $hold.Dispose() }
  Check ((Get-Content -Raw (Join-Path $fallbackDir 'runtime\frontend\index.html')).Trim() -eq 'new') "fallback: index.html is the new version's"
  Check (Test-Path (Join-Path $fallbackDir 'runtime\frontend\assets\index-NEWHASH.js')) 'fallback: the new frontend bundle is installed'
  Check (-not (Test-Path (Join-Path $fallbackDir 'runtime\frontend.next'))) 'fallback: frontend.next is removed after copying'

  Write-Host "`n5. setup exits non-zero when the frontend swap fails"
  $swapFailDir = Seed-Install 'swapfail' $false
  New-Item -ItemType Directory -Force -Path (Join-Path $swapFailDir 'runtime\frontend.old') | Out-Null
  $oldBlock = Join-Path $swapFailDir 'runtime\frontend.old\locked.txt'
  Set-Content -Path $oldBlock -Value 'locked'
  $indexPath = Join-Path $swapFailDir 'runtime\frontend\index.html'
  $holdOld = [IO.File]::Open($oldBlock, 'Open', 'Read', 'None')
  $holdIndex = [IO.File]::Open($indexPath, 'Open', 'Read', 'None')
  try { Run-SetupExpectFailure $setup $swapFailDir 'swapfail' } finally { $holdIndex.Dispose(); $holdOld.Dispose() }
  Check ((Get-Content -Raw $indexPath).Trim() -eq 'old') "swapfail: the old index.html is still in place"
  Check (Test-Path (Join-Path $swapFailDir 'runtime\frontend\assets\index-OLDHASH.js')) 'swapfail: the old frontend bundle is still there'
}
finally {
  foreach ($label in 'prune') {
    $un = Join-Path $work "install-$label\unins000.exe"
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
