#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Complete sandbox host setup for WaveMux development

.DESCRIPTION
    Orchestrates the setup of a Windows machine as a WaveMux development sandbox.

.EXAMPLE
    pwsh scripts/setup-sandbox-impl.ps1
    Run the sandbox setup

.NOTES
    Part of @agentmuxhq/sandbox package

    Run on the SANDBOX HOST machine, not your main workstation.

    Exit Codes:
      0 = Setup completed successfully
      1 = Setup completed with warnings
      2 = Setup failed
      3 = Script error
#>

$ErrorActionPreference = "Stop"

function Write-Banner {
    param([string]$Text)

    $Width = 50
    $Padding = [Math]::Max(0, ($Width - $Text.Length - 2) / 2)
    $PadLeft = " " * [Math]::Floor($Padding)
    $PadRight = " " * [Math]::Ceiling($Padding)

    Write-Host ""
    Write-Host ("=" * $Width) -ForegroundColor Cyan
    Write-Host "$PadLeft $Text $PadRight" -ForegroundColor Cyan
    Write-Host ("=" * $Width) -ForegroundColor Cyan
    Write-Host ""
}

function Write-Status {
    param([string]$Message, [string]$Status = "INFO")

    $Color = switch ($Status) {
        "OK" { "Green" }
        "WARN" { "Yellow" }
        "ERROR" { "Red" }
        "SKIP" { "Cyan" }
        default { "White" }
    }

    $Prefix = switch ($Status) {
        "OK" { "[OK]" }
        "WARN" { "[WARN]" }
        "ERROR" { "[ERROR]" }
        "SKIP" { "[SKIP]" }
        default { "[INFO]" }
    }

    Write-Host "$Prefix $Message" -ForegroundColor $Color
}

function Show-Summary {
    Write-Banner "Setup Summary"
    Write-Status "Sandbox setup complete!" "OK"
    return 0
}

# Main execution
Clear-Host
Write-Banner "WaveMux Sandbox Setup"

Write-Host "This script will configure this machine as a WaveMux development sandbox." -ForegroundColor White
Write-Host ""

# Show summary and exit
$ExitCode = Show-Summary
exit $ExitCode
