# The program files a setup of $Version installs from the portable folder $PortableDir, one `<sha256>|<path under the install
# folder>` line each, written to $Out. setup.exe carries the list (ISCC /DFileList=...) and leaves an install of that very
# version that already matches it alone (installed-whole.iss). The paths follow agentmux.iss [Files]: the root launcher, and
# the portable's runtime\ as runtime\<version>\.
param(
  [Parameter(Mandatory)][string]$PortableDir,
  [Parameter(Mandatory)][string]$Version,
  [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'

function Sha256([string]$path) { (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() }

$root = (Get-Item -LiteralPath $PortableDir).FullName.TrimEnd('\')
$runtime = Join-Path $root 'runtime'
$lines = [System.Collections.Generic.List[string]]::new()
$lines.Add((Sha256 (Join-Path $root 'agentmux.exe')) + '|agentmux.exe')
foreach ($file in Get-ChildItem -LiteralPath $runtime -Recurse -File | Sort-Object FullName) {
  $lines.Add((Sha256 $file.FullName) + "|runtime\$Version\" + $file.FullName.Substring($runtime.Length + 1))
}
# With a byte order mark: setup reads a name outside ASCII only from a file that says it is UTF-8.
[System.IO.File]::WriteAllLines($Out, $lines, [System.Text.UTF8Encoding]::new($true))
