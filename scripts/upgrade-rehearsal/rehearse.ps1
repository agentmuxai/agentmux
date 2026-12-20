<#
.SYNOPSIS
  The pre-publish upgrade rehearsal, Windows Headless slice (docs/specs/SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19.md, section 4.5).

.DESCRIPTION
  The previous release's own, unmodified Windows Headless program upgrades itself to the real, signed candidate that is not published yet.
  The program reads GitHub's addresses and nothing else, so this makes those names point at a local server that holds the candidate's
  files and trusts a CA made here for them, in this machine only, which must be a disposable one (a GitHub-hosted runner). Nothing is
  published, no second release or tag exists, and nothing a person can reach serves the candidate. The same three cases as the Linux
  rehearsal (scripts/upgrade-rehearsal/rehearse.sh, scripts/headless-upgrade-harness/run.sh rehearsal): the upgrade, a changed file
  refused, and a candidate that does not come up rolled back. The Windows hand-over is the one the desktop uses (a junction moved by
  the helper after the server has exited); the logon task and the Windows service are proved on the test hosts, not here.

  Prints `==`, `--`, `  PASS` and `  FAIL` lines, as the Linux harness does, and exits 1 when a case fails.

.PARAMETER From     The previous release's version, like 0.60.89.
.PARAMETER Tag      The candidate's tag, like v0.60.90.
.PARAMETER Release  A folder with the candidate's Windows Headless package and its signed manifest, envelope and signatures.
.PARAMETER Floor    The UPGRADE_FLOOR file of the candidate's commit.
#>
param(
  [Parameter(Mandatory)][string]$From,
  [Parameter(Mandatory)][string]$Tag,
  [Parameter(Mandatory)][string]$Release,
  [Parameter(Mandatory)][string]$Floor
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($From -notmatch '^\d+\.\d+\.\d+$' -or $Tag -notmatch '^v\d+\.\d+\.\d+$') { Write-Host "::error::usage: rehearse.ps1 <previous version> <candidate tag> <release folder> <UPGRADE_FLOOR file>"; exit 2 }
$To = $Tag.Substring(1)
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$Release = (Resolve-Path $Release).Path
$Floor = (Resolve-Path $Floor).Path

# The trust store and the hosts file of this machine are changed below: a machine somebody keeps is not for that.
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -and $env:REHEARSAL_DISPOSABLE -ne 'yes') {
  Write-Host "::error::the upgrade rehearsal changes the machine's trust store and hosts file: it runs on a GitHub-hosted runner only (RUNNER_ENVIRONMENT is '$($env:RUNNER_ENVIRONMENT)')"; exit 2
}
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) { Write-Host "::error::the rehearsal needs an administrator (a hosted runner is one)"; exit 2 }
$pkgName = "agentmux-headless-$To-windows-x64.zip"
if (-not (Test-Path (Join-Path $Release $pkgName))) { Write-Host "::error::$pkgName is not in the release folder"; exit 2 }
if ([version]$From -ge [version]$To) { Write-Host "::error::the candidate $To is not newer than the previous release $From, so the program under test would not treat it as an upgrade"; exit 2 }

$W = Join-Path ($(if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() })) ("rehearsal-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $W | Out-Null
$HostsFile = Join-Path $env:SystemRoot 'System32\drivers\etc\hosts'
$HostsMark = '# agentmux-upgrade-rehearsal'
$CaSubject = 'AgentMux upgrade rehearsal CA (throwaway)'
$script:ServeProc = $null
$script:Failed = 0
$Names = @('api.github.com', 'github.com', 'raw.githubusercontent.com')

function Pass([string]$m) { Write-Host "  PASS $m" }
function Fail([string]$m) { Write-Host "  FAIL $m"; $script:Failed++ }

# What was changed on this machine is put back (later steps of the job still talk to GitHub), and what ran is stopped.
function Undo {
  try { if ($script:ServeProc -and -not $script:ServeProc.HasExited) { Stop-Process -Id $script:ServeProc.Id -Force } } catch {}
  try { Stop-Headless } catch {}
  try {
    $kept = Get-Content $HostsFile | Where-Object { $_ -notmatch [regex]::Escape($HostsMark) + '$' }
    Set-Content -Path $HostsFile -Value $kept
  } catch {}
  try { certutil -delstore Root $CaSubject | Out-Null } catch {}
  try { Remove-Item -Recurse -Force $W -ErrorAction SilentlyContinue } catch {}
}

function Run-Native([string]$Exe, [string[]]$ArgList) {
  $ErrorActionPreference = 'Continue'
  $out = & $Exe @ArgList 2>&1 | Out-String
  if ($LASTEXITCODE -ne 0) { throw "$Exe $($ArgList -join ' ') exited $LASTEXITCODE`n$out" }
  $out
}

try {
  # 1. The previous release's own program, from its real release and checked against that release's own signed manifest, before the
  #    network is changed (it is fetched from the real github.com).
  Write-Host "== the previous release, v$From"
  $prev = Join-Path $W 'previous'
  New-Item -ItemType Directory -Path $prev | Out-Null
  $prevPkg = "agentmux-headless-$From-windows-x64.zip"
  foreach ($f in @($prevPkg, "AgentMux-$From-manifest.json", "AgentMux-$From-envelope.json", "AgentMux-$From-envelope.json.sig", "AgentMux-$From-envelope.json.sshsig")) {
    $ok = $false
    for ($i = 1; $i -le 3 -and -not $ok; $i++) {
      & curl.exe -fsSL -o (Join-Path $prev $f) "https://github.com/agentmuxai/agentmux/releases/download/v$From/$f"
      if ($LASTEXITCODE -eq 0) { $ok = $true } else { Start-Sleep -Seconds 5 }
    }
    if (-not $ok) { Write-Host "::error::could not download $f of v$From"; exit 1 }
  }
  $keyId = ((Get-Content (Join-Path $prev "AgentMux-$From-envelope.json.sig") -TotalCount 1) -split ' ')[0]
  Run-Native node @("$Root\scripts\release-manifest.mjs", 'verify', '--dir', $prev, '--tag', "v$From", '--id', $keyId, '--keys-file', "$Root\crates\common\update-keys.json") | Write-Host
  $check = @'
const { createHash } = require("node:crypto");
const { readFileSync } = require("node:fs");
const [dir, name, version] = process.argv.slice(1);
const m = JSON.parse(readFileSync(`${dir}/AgentMux-${version}-manifest.json`, "utf8"));
const f = m.files.find((x) => x.name === name);
if (!f) throw new Error(`${name} is not in the signed manifest of v${version}`);
const bytes = readFileSync(`${dir}/${name}`);
const got = createHash("sha256").update(bytes).digest("hex");
if (got !== f.sha256 || bytes.length !== f.size) throw new Error(`${name} is not what v${version} signed (sha256 ${got})`);
console.log(`${name} is what v${version} signed`);
'@
  Set-Content -Path (Join-Path $W 'check-package.js') -Value $check
  Run-Native node @((Join-Path $W 'check-package.js'), $prev, $prevPkg, $From) | Write-Host

  # 2. A CA for the three names, made here and thrown away: it can sign for those names only, and nothing keeps its key.
  Write-Host "== a throwaway CA for GitHub's three names"
  $openssl = @("$env:ProgramFiles\Git\usr\bin\openssl.exe", "$env:ProgramFiles\Git\mingw64\bin\openssl.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
  if (-not $openssl) { $c = Get-Command openssl -ErrorAction SilentlyContinue; if ($c) { $openssl = $c.Source } }
  if (-not $openssl) { Write-Host "::error::openssl is needed (Git for Windows has it)"; exit 1 }
  Push-Location $W
  try {
    Run-Native $openssl @('ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', 'ca.key') | Out-Null
    Run-Native $openssl @('req', '-x509', '-new', '-key', 'ca.key', '-sha256', '-days', '1', '-subj', "/CN=$CaSubject",
        '-addext', 'basicConstraints=critical,CA:TRUE,pathlen:0', '-addext', 'keyUsage=critical,keyCertSign,cRLSign',
        '-addext', 'nameConstraints=critical,permitted;DNS:api.github.com,permitted;DNS:github.com,permitted;DNS:raw.githubusercontent.com', '-out', 'ca.crt') | Out-Null
    Run-Native $openssl @('ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', 'server.key') | Out-Null
    Run-Native $openssl @('req', '-new', '-key', 'server.key', '-subj', '/CN=github.com', '-out', 'server.csr') | Out-Null
    Set-Content -Path server.ext -Encoding ascii -Value "subjectAltName=DNS:api.github.com,DNS:github.com,DNS:raw.githubusercontent.com`nbasicConstraints=critical,CA:FALSE`nkeyUsage=critical,digitalSignature`nextendedKeyUsage=serverAuth"
    Run-Native $openssl @('x509', '-req', '-in', 'server.csr', '-CA', 'ca.crt', '-CAkey', 'ca.key', '-CAcreateserial', '-days', '1', '-sha256', '-extfile', 'server.ext', '-out', 'server.crt') | Out-Null
    Run-Native $openssl @('verify', '-CAfile', 'ca.crt', 'server.crt') | Write-Host
  } finally { Pop-Location }
  Run-Native certutil @('-addstore', '-f', 'Root', (Join-Path $W 'ca.crt')) | Out-Null
  foreach ($n in $Names) { Add-Content -Path $HostsFile -Value "127.0.0.1 $n $HostsMark" -Encoding ascii }

  # 3. The candidate's files, served as GitHub.
  Write-Host "== serving $Tag's files as GitHub"
  $TamperFlag = Join-Path $W 'tamper'
  $script:ServeProc = Start-Process -FilePath node -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $W 'serve.log') -RedirectStandardError (Join-Path $W 'serve.err') -ArgumentList @(
    "$Root\scripts\test-release\serve.mjs", '--hosts', '--dir', $Release, '--tag', $Tag, '--floor', $Floor,
    '--cert', (Join-Path $W 'server.crt'), '--key', (Join-Path $W 'server.key'), '--port', '443', '--tamper', $pkgName, '--tamper-flag', $TamperFlag)
  $latest = $null
  for ($i = 0; $i -lt 30 -and -not $latest; $i++) {
    try { $latest = (& curl.exe -fsS --ssl-no-revoke https://api.github.com/repos/agentmuxai/agentmux/releases/latest 2>$null | ConvertFrom-Json).tag_name } catch { $latest = $null }
    if (-not $latest) { if ($script:ServeProc.HasExited) { break }; Start-Sleep -Seconds 1 }
  }
  if ($latest -ne $Tag) { Write-Host "::error::the local source says the latest release is '$latest', not $Tag"; Get-Content (Join-Path $W 'serve.log'), (Join-Path $W 'serve.err') -ErrorAction SilentlyContinue | Write-Host; exit 1 }
  $realSha = (Get-FileHash -Algorithm SHA256 (Join-Path $Release $pkgName)).Hash.ToLower()
  & curl.exe -fsS --ssl-no-revoke -o (Join-Path $W 'served.bin') "https://github.com/agentmuxai/agentmux/releases/download/$Tag/$pkgName"
  $servedSha = (Get-FileHash -Algorithm SHA256 (Join-Path $W 'served.bin')).Hash.ToLower()
  if ($servedSha -ne $realSha) { Write-Host "::error::the local source does not serve the candidate's package as it is"; exit 1 }
  Write-Host "the local source answers as GitHub: latest is $latest, and $pkgName is served unchanged ($realSha)"

  # 4. The cases. The install is where the install command makes it: <...>\AgentMux\Headless\<version>, with a `current` junction.
  $Base = Join-Path $W 'AgentMux\Headless'
  $Data = Join-Path $W 'data'
  $Port = 7391
  $agentmux = Join-Path $Base 'current\bin\agentmux.exe'
  function Ag([string[]]$ArgList) { $ErrorActionPreference = 'Continue'; & $agentmux --channel ci --home $Data @ArgList 2>&1 | Out-String }
  function Stop-Headless { $ErrorActionPreference = 'Continue'; if (Test-Path $agentmux) { & $agentmux --channel ci --home $Data stop --force 2>&1 | Out-Null } }
  function Version-Now {
    try { $out = Ag @('status'); if ($LASTEXITCODE -ne 0) { return $null }; if ($out -match '(\d+\.\d+\.\d+)') { return $Matches[1] } } catch {}
    $null
  }
  function Wait-Version([string]$v, [int]$Seconds) { $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.Elapsed.TotalSeconds -lt $Seconds) { if ((Version-Now) -eq $v) { return $true }; Start-Sleep -Seconds 2 }; $false }
  function Current-Is([string]$v) {
    $item = Get-Item (Join-Path $Base 'current') -ErrorAction SilentlyContinue
    if (-not $item -or -not $item.Target) { return $false }
    (Split-Path -Leaf (@($item.Target)[0].TrimEnd('\'))) -eq $v
  }
  function Result-Is([string]$outcome) {
    $f = Join-Path $Base 'upgrade\result.json'
    if (-not (Test-Path $f)) { return $false }
    try { (Get-Content $f -Raw | ConvertFrom-Json).outcome -eq $outcome } catch { $false }
  }
  function Wait-Result([string]$outcome) { for ($i = 0; $i -lt 30; $i++) { if (Result-Is $outcome) { return $true }; Start-Sleep -Seconds 2 }; $false }
  function Untouched([string]$v) { ((Version-Now) -eq $v) -and (Current-Is $v) -and -not (Get-ChildItem $Base -Directory | Where-Object { $_.Name -like '*.new' }) }
  function Dump-Logs {
    Write-Host '--- helper.log'; Get-Content (Join-Path $Base 'upgrade\helper.log') -ErrorAction SilentlyContinue | Write-Host
    Write-Host '--- server log'; Ag @('logs', '--lines', '60') | Write-Host
  }
  # `update --yes --now`, bounded: the command follows an upgrade for up to 30 minutes, and a hung one must not hold the job.
  function Update-Bounded([int]$Seconds, [string]$LogFile) {
    $p = Start-Process -FilePath $agentmux -PassThru -NoNewWindow -RedirectStandardOutput $LogFile -RedirectStandardError "$LogFile.err" `
      -ArgumentList @('--channel', 'ci', '--home', $Data, 'update', '--yes', '--now', '--version', $To)
    if (-not $p.WaitForExit($Seconds * 1000)) { try { Stop-Process -Id $p.Id -Force } catch {}; return 124 }
    $p.ExitCode
  }
  function Show-Log([string]$f) { Get-Content $f, "$f.err" -ErrorAction SilentlyContinue | Write-Host }
  function Unpack([string]$zip, [string]$dest) {
    if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
    New-Item -ItemType Directory -Path $dest | Out-Null
    & tar.exe -xf $zip -C $dest
    if ($LASTEXITCODE -ne 0) { throw "could not unpack $zip" }
  }
  function Install-Previous {
    Stop-Headless
    Start-Sleep -Seconds 2
    if (Test-Path $Base) {
      cmd /c rmdir (Join-Path $Base 'current') 2>$null | Out-Null
      Remove-Item -Recurse -Force $Base
    }
    if (Test-Path $Data) { Remove-Item -Recurse -Force $Data }
    Remove-Item -Force $TamperFlag -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Path $Base | Out-Null
    $un = Join-Path $W 'unpack'
    Unpack (Join-Path $prev $prevPkg) $un
    Move-Item (Get-ChildItem $un -Directory | Select-Object -First 1).FullName (Join-Path $Base $From)
    New-Item -ItemType Junction -Path (Join-Path $Base 'current') -Target (Join-Path $Base $From) | Out-Null
    $out = Ag @('start', '--port', "$Port", '--secret-store', 'file')
    if (-not (Wait-Version $From 120)) { Write-Host $out; return $false }
    $true
  }
  $candidateZip = Join-Path $Release $pkgName

  Write-Host "== rehearsal: $From -> $To"

  # 1. The upgrade.
  Write-Host '-- case 1: the upgrade'
  if (Install-Previous) {
    Pass "the previous release's Headless runs as $From"
    $check = Ag @('update', '--check')
    if ($check -match [regex]::Escape("$From -> $To")) { Pass "update --check finds $To as the latest release" } else { Fail "update --check did not find $To"; Write-Host $check }
    $code = Update-Bounded 900 (Join-Path $W 'update.log')
    Show-Log (Join-Path $W 'update.log')
    if ($code -eq 0) { Pass 'update --yes ended well' } else { Fail "update --yes exited $code"; Dump-Logs }
    if (Wait-Version $To 120) { Pass "the candidate answers as $To" } else { Fail "the candidate does not answer as $To" }
    if (Current-Is $To) { Pass "current leads to $To" } else { Fail "current does not lead to $To" }
    if (Wait-Result 'ok') { Pass 'the result says ok' } else { Fail 'the result does not say ok'; Dump-Logs }
    $recorded = (Get-Content (Join-Path $Base 'upgrade\previous') -ErrorAction SilentlyContinue | Select-Object -First 1)
    if ($recorded -and $recorded.Trim() -eq $From) { Pass 'the previous version is recorded' } else { Fail "the previous version is not $From" }
    if (Get-ChildItem $Base -Directory | Where-Object { $_.Name -like '*.new' }) { Fail 'a half-unpacked folder remains' } else { Pass 'no half-unpacked folder remains' }
  } else { Fail "the previous release's Headless did not start as $From" }

  # 2. A changed file is refused (the case that shows the rehearsal can fail).
  Write-Host '-- case 2: a changed file is refused'
  if (Install-Previous) {
    New-Item -ItemType File -Path $TamperFlag | Out-Null
    $code = Update-Bounded 600 (Join-Path $W 'tampered.log')
    Remove-Item -Force $TamperFlag -ErrorAction SilentlyContinue
    $text = (Get-Content (Join-Path $W 'tampered.log'), (Join-Path $W 'tampered.log.err') -ErrorAction SilentlyContinue | Out-String)
    if ($code -ne 0 -and $text -match '(?i)larger than|size|hash|sha' -and (Untouched $From)) {
      Pass "a changed file is refused, $From keeps answering and nothing is left half-unpacked"
      Write-Host ("    the refusal: " + (($text -split "`n" | Where-Object { $_ -match '(?i)larger than|size|hash|sha' } | Select-Object -First 1)))
    } else { Fail 'a changed file was not refused as one'; Write-Host $text; Dump-Logs }
  } else { Fail "the previous release's Headless did not start as $From" }

  # 3. Rollback: the candidate's server program is replaced in the staged copy only (a staged folder is used as it is), by a program
  #    that does not come up, so the helper puts the previous version back. (A Windows program cannot be made to ignore the server's
  #    arguments and wait, as a shell script can, so this one ends at once; the helper rolls back on a candidate that exits before it
  #    answers as it does on one that never answers.)
  Write-Host '-- case 3: a candidate whose server does not come up is rolled back'
  if (Install-Previous) {
    $un = Join-Path $W 'hang'
    Unpack $candidateZip $un
    Move-Item (Get-ChildItem $un -Directory | Select-Object -First 1).FullName (Join-Path $Base $To)
    Copy-Item (Join-Path $env:SystemRoot 'System32\whoami.exe') (Join-Path $Base "$To\bin\agentmux-srv.exe") -Force
    $code = Update-Bounded 1500 (Join-Path $W 'hang.log')
    Show-Log (Join-Path $W 'hang.log')
    if ((Wait-Version $From 900) -and (Current-Is $From) -and (Wait-Result 'rolled_back')) { Pass "a candidate whose server does not come up is rolled back to $From" }
    else { Fail "no rollback to $From"; Dump-Logs }
  } else { Fail "the previous release's Headless did not start as $From" }
}
finally {
  Undo
}

Write-Host ''
if ($script:Failed -eq 0) { Write-Host 'all cases passed'; exit 0 }
Write-Host "$($script:Failed) case(s) FAILED"
Write-Host "::error::the upgrade rehearsal from v$From to $Tag failed: see the cases above"
exit 1
