# The first-run check for Windows (docs/specs/SPEC_FIRST_RUN_GUIDED_SETUP_2026_12_03.md, section 7): run it on a machine with
# nothing on it but AgentMux (Windows Sandbox, or a VM restored from a clean snapshot) and it records, step by step, what that
# machine has and what each goal still needs, by asking AgentMux itself (`agentmux setup --check --json`). It changes nothing on
# the machine except, with -Install, installing AgentMux Headless with the one-command installer.
#
# Usage: first-run-check.ps1 [-Goal agent,container] [-Out DIR] [-AgentMux PATH] [-Install] [-Expect report|ready]
#   -Goal       what the person wants to do first: agent, container, or both (default: agent)
#   -Out        where result.json and check.json go (default: .\first-run-check-out)
#   -AgentMux   the agentmux program (default: agentmux on the PATH)
#   -Install    first install AgentMux Headless with scripts\install\install.ps1 beside this folder
#   -Expect     report (default): record the baseline and exit 0 whatever the machine lacks
#               ready: the machine is meant to be set up: exit 1 when any step is not done (a release check)
# Exit: 0 done, 1 a step is open under -Expect ready, 2 the check itself could not run.
param(
    [string[]]$Goal = @('agent'),
    [string]$Out = '.\first-run-check-out',
    [string]$AgentMux = '',
    [switch]$Install,
    [ValidateSet('report', 'ready')][string]$Expect = 'report'
)
$ErrorActionPreference = 'Stop'

function Stop-Check([string]$Message) {
    [Console]::Error.WriteLine($Message)
    exit 2
}

# `-File` passes `agent,container` as one string.
$Goal = @($Goal | ForEach-Object { $_ -split ',' } | Where-Object { $_ })

foreach ($g in $Goal) {
    if ($g -notin 'agent', 'container') { Stop-Check "first-run-check: -Goal is agent or container, not '$g'" }
}
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$start = [DateTimeOffset]::UtcNow

if ($Install) {
    Write-Host 'first-run-check: installing AgentMux Headless'
    try {
        & (Join-Path $PSScriptRoot '..\install\install.ps1') -Headless *> (Join-Path $Out 'install.log')
    } catch {
        Stop-Check "first-run-check: the install failed: $($_.Exception.Message)"
    }
}

if (-not $AgentMux) {
    $found = Get-Command agentmux -ErrorAction SilentlyContinue
    # The installer puts its bin folder on the PATH in the registry, which this session does not see until it is reopened.
    $installed = Join-Path $env:LOCALAPPDATA 'AgentMux\Headless\current\bin\agentmux.exe'
    if ($found) { $AgentMux = $found.Source }
    elseif (Test-Path -LiteralPath $installed) { $AgentMux = $installed }
    else { Stop-Check 'first-run-check: no agentmux program found (give -AgentMux, or -Install)' }
}

$goalArgs = @()
foreach ($g in $Goal) { $goalArgs += '--goal'; $goalArgs += $g }
$checkFile = Join-Path $Out 'check.json'
# The check exits 1 when a step is open, which is an answer here, not a failure of the check.
# Windows PowerShell 5.1 turns a native program's stderr into a terminating error under 'Stop': the program's words are the answer here.
$ErrorActionPreference = 'Continue'
& $AgentMux setup --check --json @goalArgs 2> (Join-Path $Out 'check.err') | Set-Content -Encoding utf8 $checkFile
$code = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
try { $check = Get-Content -Raw $checkFile | ConvertFrom-Json } catch { $check = $null }
if ($code -gt 1 -or -not $check -or -not $check.statuses) {
    Stop-Check "first-run-check: the check could not run (exit $code)"
}

$open = 0
$steps = @()
Write-Host "first-run-check: goals: $($Goal -join ',')"
foreach ($p in $check.statuses.PSObject.Properties) {
    $pass = $p.Value -eq 'ok'
    if (-not $pass) { $open++ }
    Write-Host ('  {0,-5} {1,-17} {2}' -f $(if ($pass) { 'pass' } else { 'TODO' }), $p.Name, $p.Value)
    $steps += [ordered]@{ id = $p.Name; status = $p.Value; pass = $pass }
}
$result = [ordered]@{
    goals = ($Goal -join ',')
    expect = $Expect
    open = $open
    duration_ms = [int]([DateTimeOffset]::UtcNow - $start).TotalMilliseconds
    steps = $steps
}
$result | ConvertTo-Json -Depth 4 | Set-Content -Encoding utf8 (Join-Path $Out 'result.json')
Write-Host "first-run-check: $open step(s) open; written to $Out\result.json"

if ($Expect -eq 'ready' -and $open -gt 0) { exit 1 }
exit 0
