<#
.SYNOPSIS  Update helper binaries without a leak window (WFP persistent filters stay while the service is replaced).
.DESCRIPTION Never calls restore. Stops the service only AFTER the new binaries are staged next to the old ones, renames
 old -> .prev, new -> live, starts the service, rolls back if it does not reach Running within 20 s.
 Persistent WFP filters (FWPM_FILTER_FLAG_PERSISTENT, boot-time) are owned by the BFE, not by the service.
#>
[CmdletBinding()]
param([string]$BinDir = $PSScriptRoot, [switch]$DryRun)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'common.ps1')
Assert-Admin $DryRun.IsPresent
$dry = $DryRun.IsPresent
foreach ($f in 'cirquora-netd.exe', 'cirquora-restore.exe') { if (-not (Test-Path -LiteralPath (Join-Path $BinDir $f))) { throw "missing $f in $BinDir" } }
$live = Join-Path $script:InstallDir 'cirquora-netd.exe'
Write-Step 'stage'
Invoke-Step $dry "copy new exe to $live.new" { Copy-Item -LiteralPath (Join-Path $BinDir 'cirquora-netd.exe') -Destination "$live.new" -Force }
Write-Step 'swap and restart (BFE keeps the persistent filters)'
Invoke-Step $dry "Stop-Service; rename live -> .prev; rename .new -> live; Start-Service" {
    Stop-Service -Name $script:ServiceName -Force
    Move-Item -LiteralPath $live -Destination "$live.prev" -Force
    Move-Item -LiteralPath "$live.new" -Destination $live -Force
    Start-Service -Name $script:ServiceName
    $ok = $false
    foreach ($i in 1..40) { if ((Get-Service -Name $script:ServiceName).Status -eq 'Running') { $ok = $true; break }; Start-Sleep -Milliseconds 500 }
    if (-not $ok) {
        Write-Warning 'new helper did not start: rolling back (filters were never touched)'
        Stop-Service -Name $script:ServiceName -Force -ErrorAction SilentlyContinue
        Move-Item -LiteralPath "$live.prev" -Destination $live -Force
        Start-Service -Name $script:ServiceName
        throw 'update failed; previous version restored'
    }
    Copy-Item -LiteralPath (Join-Path $BinDir 'cirquora-restore.exe') -Destination (Join-Path $script:InstallDir 'cirquora-restore.exe') -Force
}
Write-Step 'done'
