#!/usr/bin/env pwsh
<#
.SYNOPSIS
  What to sign in an unpacked Windows portable or Headless package, and the check that it was signed by us.

.DESCRIPTION
  Used by the release workflow's Windows signing jobs (.github/workflows/build-windows.yml, job `sign`, for the portable
  and the installer; .github/workflows/build-server-package.yml, job `sign-windows`, for the Headless .zip) and by the
  release's signature check (release-core.yml, job `check-signed-windows`), around the Azure Artifact Signing action.
  -Layout portable (the default) is the desktop portable's folder; -Layout headless is the Headless package's one top
  folder, whose programs are in bin\.

  -Action list    Writes the path of every .exe and .dll under -Dir that carries no signature to -ListFile, one per
                  line. A file that is already signed (a vendor's, such as the graphics libraries CEF ships) is left as
                  it is: signing it again would replace its publisher with ours. Fails when nothing is unsigned, or when
                  a file the app cannot run without (agentmux.exe, the host, the server, the two tools and the tray helper) is not in the list
                  and not signed by us already: a package that lost them is not what was meant to be signed.
  -Action audit   Checks that every .exe under -Dir is signed by -Subject, valid and timestamped, and that every .dll carries
                  a signature (a vendor's stays as the vendor signed it). Nothing is listed or signed: it is the release's
                  own check of what it is about to publish. Fails naming every program that is not.
  -Action verify  Checks every file in -ListFile now carries a valid signature whose subject names -Subject, with a
                  timestamp (so it stays valid after the certificate's short lifetime ends), and that the files the app
                  cannot run without are signed by us. Fails on the first miss, naming the file.

  Nothing here signs anything or holds any credential.
#>
param(
  [Parameter(Mandatory = $true)][ValidateSet("list", "verify", "audit")][string]$Action,
  [Parameter(Mandatory = $true)][string]$Dir,
  [string]$ListFile,
  [string]$Subject = "AgentMux Corp",
  [ValidateSet("portable", "headless")][string]$Layout = "portable"
)
$ErrorActionPreference = "Stop"
if ($Action -ne "audit" -and -not $ListFile) { throw "-ListFile is needed for -Action $Action" }

# The files an AgentMux portable (or Headless package) cannot run without, relative to its folder (the version is the binaries' own).
function Get-Required([string]$root) {
  if ($Layout -eq "headless") {
    # The Headless package: one folder with bin\ (scripts/package-server.sh). agentmuxw.exe is there when the build made it.
    $bin = Join-Path $root "bin"
    $req = @("agentmux", "agentmux-srv", "agentmux-mcp", "agentmux-bashwrap", "agentmux-tray") | ForEach-Object { Join-Path $bin "$_.exe" }
    foreach ($f in $req) { if (-not (Test-Path -LiteralPath $f)) { throw "the Headless package lacks ${f}" } }
    return $req
  }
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

if ($Action -eq "audit") {
  $bad = 0
  $exes = 0
  foreach ($f in Get-ChildItem -LiteralPath $root -Recurse -File | Where-Object { $_.Extension -in ".exe", ".dll" }) {
    $sig = Get-AuthenticodeSignature -LiteralPath $f.FullName
    if ($f.Extension -eq ".exe") {
      $exes++
      $why = Test-OurSignature $sig $Subject
    } elseif ($sig.Status -eq "NotSigned") {
      $why = "not signed"
    } else {
      $why = $null
    }
    if ($why) { Write-Host "::error::$($f.FullName.Substring($root.Length).TrimStart('\', '/')) : $why"; $bad++ }
  }
  if ($exes -eq 0) { throw "no .exe under ${root}: is this the right folder?" }
  if ($bad -gt 0) { throw "$bad program(s) under ${root} are not signed as they should be" }
  Write-Host "every .exe is signed by '$Subject', valid and timestamped ($exes programs), and every .dll is signed: $root"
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
# What the app cannot run without is checked in a portable or Headless folder only: the installer is one file.
$marker = if ($Layout -eq "headless") { Join-Path $root "bin\agentmux.exe" } else { Join-Path $root "agentmux.exe" }
if (Test-Path -LiteralPath $marker) {
  foreach ($r in Get-Required $root | Where-Object { $files -notcontains $_ }) {
    $why = Test-OurSignature (Get-AuthenticodeSignature -LiteralPath $r) $Subject
    if ($why) { Write-Host "::error::${r} : $why"; $bad++ }
  }
}
if ($bad -gt 0) { throw "$bad signature check(s) failed" }
Write-Host "signed by '$Subject', valid and timestamped: $($files.Count) files"
