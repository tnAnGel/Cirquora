<#
.SYNOPSIS  Emergency restore of the network on Windows: removes every Cirquora WFP filter, route, Wintun adapter and DNS override.
.DESCRIPTION Works without the service. Needs an elevated prompt. Idempotent. Exit code 0 = clean.
#>
[CmdletBinding()]
param([switch]$Yes, [switch]$DryRun, [string]$RestoreExe)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'common.ps1')
Assert-Admin $DryRun.IsPresent
$rb = Find-Restore $RestoreExe
if (-not $rb) { throw 'cirquora-restore.exe not found (looked in the install directory and next to this script)' }
$a = @('--state-dir', $script:StateDir)
if ($DryRun) { $a += '--dry-run' }
if ($Yes) { $a += '--yes' }
& $rb @a
exit $LASTEXITCODE
