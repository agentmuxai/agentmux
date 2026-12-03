#!/usr/bin/env pwsh
<#
.SYNOPSIS
  What to sign in an unpacked Windows portable, and the check that it was signed by us.

.DESCRIPTION
  Used by the release workflow's Windows signing job (.github/workflows/build-windows.yml, job `sign`), around the
  Azure Artifact Signing action.

  -Action list    Writes the path of every .exe and .dll under -Dir that carries no signature to -ListFile, one per
                  line. A file that is already signed (a vendor's, such as the graphics libraries CEF ships) is left as
                  it is: signing it again would replace its publisher with ours. Fails when nothing is unsigned, or when
                  a file the app cannot run without (agentmux.exe, the host, the server, the two tools) is not in the list
                  and not signed by us already: a package that lost them is not what was meant to be signed.
  -Action verify  Checks every file in -ListFile now carries a valid signature whose subject names -Subject, with a
                  timestamp (so it stays valid after the certificate's short lifetime ends), and that the files the app
                  cannot run without are signed by us. Fails on the first miss, naming the file.

  Nothing here signs anything or holds any credential.
#>
param(
  [Parameter(Mandatory = $true)][ValidateSet("list", "verify")][string]$Action,
  [Parameter(Mandatory = $true)][string]$Dir,
  [Parameter(Mandatory = $true)][string]$ListFile,
  [string]$Subject = "AgentMux Corp"
)
$ErrorActionPreference = "Stop"

# The files an AgentMux portable cannot run without, relative to its folder (the version is the binaries' own).
function Get-Required([string]$root) {
  $runtime = Join-Path $root "runtime"
  $host_ = Get-ChildItem $runtime -File -Filter "agentmux-*.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -match '^agentmux-\d+\.\d+\.\d+\.exe$' } | Select-Object -First 1
  $srv = Get-ChildItem $runtime -File -Filter "agentmux-srv-*-windows.x64.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
  $required = @(
    (Join-Path $root "agentmux.exe"),
    (Join-Path $runtime "tools\bin\agentmux-bashwrap.exe"),
    (Join-Path $runtime "tools\bin\agentmux-mcp.exe")
  )
  if ($host_) { $required += $host_.FullName }
  if ($srv)   { $required += $srv.FullName }
  if (-not $host_ -or -not $srv) { throw "the portable has no runtime\agentmux-<version>.exe or no agentmux-srv-*-windows.x64.exe: $root" }
  foreach ($f in $required) { if (-not (Test-Path -LiteralPath $f)) { throw "the portable lacks ${f}" } }
  return $required
}

function Test-OurSignature($sig, [string]$subject) {
  if ($sig.Status -ne "Valid") { return "status is $($sig.Status)" }
  $cert = $sig.SignerCertificate
  if (-not $cert) { return "no signer certificate" }
  if ($cert.Subject -notmatch ("(^|, )CN=" + [regex]::Escape($subject) + "(,|$)")) { return "signed by '$($cert.Subject)', not '$subject'" }
  if (-not $sig.TimeStamperCertificate) { return "no timestamp" }
  return $null
}

$root = (Resolve-Path -LiteralPath $Dir).Path

if ($Action -eq "list") {
  $unsigned = New-Object System.Collections.Generic.List[string]
  $signedAlready = 0
  foreach ($f in Get-ChildItem -LiteralPath $root -Recurse -File | Where-Object { $_.Extension -in ".exe", ".dll" }) {
    $sig = Get-AuthenticodeSignature -LiteralPath $f.FullName
    if ($sig.Status -eq "NotSigned") { $unsigned.Add($f.FullName) } else { $signedAlready++ }
  }
  if ($unsigned.Count -eq 0) { throw "no unsigned .exe or .dll under ${root}: nothing to sign (is this the right folder?)" }
  foreach ($r in Get-Required $root) {
    if ($unsigned -notcontains $r) {
      $sig = Get-AuthenticodeSignature -LiteralPath $r
      $why = Test-OurSignature $sig $Subject
      if ($why) { throw "${r} is signed but not by us ($why) and is not in the list to sign" }
    }
  }
  Set-Content -LiteralPath $ListFile -Value $unsigned -Encoding utf8
  Write-Host "to sign: $($unsigned.Count) files; already signed (left as they are): $signedAlready"
  return
}

# verify
$files = @(Get-Content -LiteralPath $ListFile | Where-Object { $_.Trim() })
if ($files.Count -eq 0) { throw "the list of files to verify is empty: $ListFile" }
$bad = 0
foreach ($f in $files) {
  $why = Test-OurSignature (Get-AuthenticodeSignature -LiteralPath $f) $Subject
  if ($why) { Write-Host "::error::${f} : $why"; $bad++ }
}
# What the app cannot run without is checked in a portable folder only: the installer is one file.
if (Test-Path -LiteralPath (Join-Path $root "agentmux.exe")) {
  foreach ($r in Get-Required $root | Where-Object { $files -notcontains $_ }) {
    $why = Test-OurSignature (Get-AuthenticodeSignature -LiteralPath $r) $Subject
    if ($why) { Write-Host "::error::${r} : $why"; $bad++ }
  }
}
if ($bad -gt 0) { throw "$bad signature check(s) failed" }
Write-Host "signed by '$Subject', valid and timestamped: $($files.Count) files"
