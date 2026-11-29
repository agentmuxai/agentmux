#Requires -Version 7
<#
.SYNOPSIS
  Installs AgentMux Headless as a Windows service from a package folder, uses it, updates it and removes it
  (docs/specs/SPEC_WINDOWS_HEADLESS_AS_A_SERVICE_2026_11_20.md, section F: the Windows-runner test).

.DESCRIPTION
  Needs an administrator PowerShell (a GitHub-hosted Windows runner is one) and a package folder: bin\agentmux.exe,
  bin\agentmux-srv.exe, web\index.html and VERSION. It installs the service on a channel of its own (default "citest") and a port of
  its own, so it leaves any other AgentMux on the computer alone, and removes everything it made, with its data, at the end
  (also when a check failed). It checks:
    1. install: the service is running, as its own virtual account, and /health answers on loopback;
    2. the port is held exclusively: another program cannot bind it;
    3. `service status --json` and `doctor` say so; the Event Log has the "running" entry of source "AgentMux Headless";
    4. `service update` from the same package changes nothing and says why;
    5. `agentmux uninstall` refuses while the service is installed;
    6. stop ends the server, start brings it back;
    7. uninstall --purge removes the service, its data and the Event Log source.
  It never uses the real mouse or keyboard. Run: pwsh scripts/ci-windows-service-check.ps1 -Package <folder>
#>
param(
  [Parameter(Mandatory = $true)][string]$Package,
  [string]$Channel = 'citest',
  [int]$Port = 17391
)

$ErrorActionPreference = 'Stop'
$failures = New-Object System.Collections.Generic.List[string]
function Check([bool]$ok, [string]$what) {
  if ($ok) { Write-Host "  ok   $what" } else { Write-Host "  FAIL $what"; $script:failures.Add($what) }
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not ([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
  throw 'this needs an administrator PowerShell'
}
$agentmux = Join-Path $Package 'bin\agentmux.exe'
foreach ($want in @('bin\agentmux.exe', 'bin\agentmux-srv.exe', 'web\index.html')) {
  if (-not (Test-Path -LiteralPath (Join-Path $Package $want))) { throw "$Package is not a package (no $want)" }
}
$name = "AgentMuxHeadless-$Channel"
$dataRoot = Join-Path $env:ProgramData "AgentMux\Headless-$Channel"
$programRoot = Join-Path $env:ProgramFiles "AgentMux\Headless-$Channel"
$sourceKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\EventLog\Application\AgentMux Headless'

# Run the program on the channel under test; returns the exit code and everything it printed.
function Run([string[]]$ArgList) {
  $out = (& $agentmux --channel $Channel @ArgList 2>&1 | Out-String)
  return @{ Code = $LASTEXITCODE; Out = $out }
}

# Up: wait for /health to answer 200 on loopback. Down: wait for it to stop answering.
function Wait-Health([bool]$Up, [int]$Seconds = 90) {
  for ($i = 0; $i -lt $Seconds; $i++) {
    $answered = $false
    try { $answered = (Invoke-WebRequest -Uri "http://127.0.0.1:$Port/health" -UseBasicParsing -TimeoutSec 3).StatusCode -eq 200 } catch { $answered = $false }
    if ($answered -eq $Up) { return $true }
    Start-Sleep -Seconds 1
  }
  return $false
}

function Service-State { (Get-Service -Name $name -ErrorAction SilentlyContinue).Status }

try {
  Write-Host "== install =="
  $r = Run @('service', 'install', '--port', "$Port")
  Write-Host $r.Out
  Check ($r.Code -eq 0) "service install exits 0 (it exited $($r.Code))"
  Check ((Service-State) -eq 'Running') "the service is running"
  Check (Wait-Health $true) "/health answers on 127.0.0.1:$Port"

  Write-Host "== the port is held exclusively =="
  $listener = $null
  $bound = $true
  try {
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, $Port)
    $listener.Start()
  } catch { $bound = $false } finally { if ($listener) { try { $listener.Stop() } catch { } } }
  Check (-not $bound) "another program cannot bind the service's port"
  $listening = @(Get-NetTCPConnection -State Listen -LocalPort $Port -ErrorAction SilentlyContinue)
  Check ($listening.Count -gt 0 -and -not ($listening | Where-Object { $_.LocalAddress -notin @('127.0.0.1', '::1') })) "it listens on loopback only"

  Write-Host "== status, doctor and the Event Log =="
  $status = (Run @('service', 'status', '--json')).Out | ConvertFrom-Json
  Check ($status.installed -eq $true -and $status.state -eq 'running') "status says installed and running"
  Check ($status.account -eq "NT SERVICE\$name") "it runs as its own virtual account ($($status.account))"
  $doctor = Run @('doctor')
  Check ($doctor.Out -match 'windows service') "doctor has a windows service line"
  Check ($doctor.Out -match "ok\s+windows service") "doctor calls the service fine"
  $entry = $null
  for ($i = 0; $i -lt 20 -and -not $entry; $i++) {
    $entry = Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = 'AgentMux Headless' } -MaxEvents 20 -ErrorAction SilentlyContinue |
      Where-Object { $_.Id -eq 1 -and $_.Message -like "*$name*is running*" } | Select-Object -First 1
    if (-not $entry) { Start-Sleep -Seconds 1 }
  }
  Check ($null -ne $entry) "the Event Log has the service's 'running' entry, with its own text"

  Write-Host "== update from the same package, uninstall refused =="
  $r = Run @('service', 'update')
  Write-Host $r.Out
  Check ($r.Code -eq 0 -and $r.Out -match 'already runs') "service update from the same version changes nothing and says so"
  $r = Run @('uninstall')
  Check ($r.Code -ne 0 -and $r.Out -match 'agentmux service uninstall') "agentmux uninstall refuses and names agentmux service uninstall"
  Check ((Service-State) -eq 'Running') "the service is still running after both"

  Write-Host "== stop and start =="
  $r = Run @('service', 'stop')
  Check ($r.Code -eq 0) "service stop exits 0 (it exited $($r.Code))"
  Check ((Service-State) -eq 'Stopped') "the service is stopped"
  Check (Wait-Health $false 30) "/health no longer answers"
  $r = Run @('service', 'start')
  Check ($r.Code -eq 0) "service start exits 0 (it exited $($r.Code))"
  Check (Wait-Health $true) "/health answers again"
} finally {
  Write-Host "== uninstall --purge =="
  $r = Run @('service', 'uninstall', '--purge', '--yes')
  Write-Host $r.Out
  Start-Sleep -Seconds 2
  Check ($null -eq (Get-Service -Name $name -ErrorAction SilentlyContinue)) "the service is gone"
  Check (-not (Test-Path -LiteralPath $dataRoot)) "its data folder is gone"
  Check (-not (Test-Path -LiteralPath $sourceKey)) "the Event Log source is gone with the last service"
  Check (Wait-Health $false 30) "/health no longer answers"
  # The program folder is kept by uninstall (spec E): this test made it, so it removes it.
  Remove-Item -LiteralPath $programRoot -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures.Count -gt 0) {
  Write-Host "`n$($failures.Count) check(s) failed:"
  $failures | ForEach-Object { Write-Host "  - $_" }
  exit 1
}
Write-Host "`nall checks passed"
