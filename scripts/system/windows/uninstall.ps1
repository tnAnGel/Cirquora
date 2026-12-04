<#
.SYNOPSIS  Uninstall the Cirquora helper. Restore first; refuse to leave filters/adapters/routes behind.
.DESCRIPTION 1) cirquora-restore (abort without removing anything if it fails) 2) stop the service, restore again
 3) verify-clean (runtime) 4) delete the service, files, wintun.dll, data. -Purge also removes %ProgramData%\Cirquora.
 The MSI/NSIS uninstaller calls this script (or cirquora-restore.exe directly) BEFORE it deletes any file.
#>
[CmdletBinding()]
param([switch]$Yes, [switch]$DryRun, [switch]$Purge, [string]$RestoreExe)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'common.ps1')
Assert-Admin $DryRun.IsPresent
$dry = $DryRun.IsPresent
$rb = Find-Restore $RestoreExe
if (-not $rb -and -not $dry) { throw 'cirquora-restore.exe not found: cannot clean the network safely, not uninstalling' }
$a = @('--state-dir', $script:StateDir, '--yes'); if ($dry) { $a += '--dry-run' }
if (-not $Yes -and -not $dry) {
    if ((Read-Host 'This removes the helper AND all Cirquora network protection. Type yes') -ne 'yes') { throw 'aborted' }
}
# Work from a temp copy of the scripts: step 4 deletes the install dir where they live.
$work = Join-Path ([IO.Path]::GetTempPath()) ('cirquora-uninst-' + [guid]::NewGuid().ToString('N'))
if (-not $dry) { New-Item -ItemType Directory -Path $work | Out-Null; Copy-Item (Join-Path $PSScriptRoot 'verify-clean.ps1'), (Join-Path $PSScriptRoot 'common.ps1') $work }
try {
    Write-Step '1/4 restore (nothing is removed if this fails)'
    Invoke-Step $dry "$rb $($a -join ' ')" { & $rb @a; if ($LASTEXITCODE -ne 0) { throw "restore failed (exit $LASTEXITCODE): NOT uninstalling. Fix the error and retry." } }
    Write-Step '2/4 stop service, restore again'
    # engine and controller first (stopping them never touches the WFP filters), then the helper
    foreach ($n in $script:EngineServiceName, $script:GatewayServiceName) {
        Invoke-Step $dry "Stop-Service $n" { if (Get-Service -Name $n -ErrorAction SilentlyContinue) { Stop-Service -Name $n -Force -ErrorAction SilentlyContinue } }
    }
    Invoke-Step $dry "Stop-Service $script:ServiceName" { if (Test-ServiceExists) { Stop-Service -Name $script:ServiceName -Force -ErrorAction SilentlyContinue } }
    Invoke-Step $dry "$rb $($a -join ' ')" { & $rb @a; if ($LASTEXITCODE -ne 0) { throw "second restore failed (exit $LASTEXITCODE); service stopped, files kept" } }
    Write-Step '3/4 verify'
    Invoke-Step $dry "verify-clean.ps1 -RuntimeOnly" { & (Join-Path $work 'verify-clean.ps1') -RuntimeOnly; if ($LASTEXITCODE -ne 0) { throw 'network is not clean; files kept' } }
    Write-Step '4/4 remove'
    foreach ($n in $script:EngineServiceName, $script:GatewayServiceName) {
        Invoke-Step $dry "sc.exe delete $n" { if (Get-Service -Name $n -ErrorAction SilentlyContinue) { Invoke-Native 'sc.exe' @('delete', $n) } }
    }
    Invoke-Step $dry "sc.exe delete $script:ServiceName" { if (Test-ServiceExists) { Invoke-Native 'sc.exe' @('delete', $script:ServiceName) } }
    Invoke-Step $dry "Remove-Item $script:InstallDir (exe, wintun.dll, scripts)" { Remove-Item -LiteralPath $script:InstallDir -Recurse -Force -ErrorAction SilentlyContinue }
    Invoke-Step $dry "Remove-Item $script:StateDir and $script:ConfigPath" {
        Remove-Item -LiteralPath $script:StateDir -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $script:ConfigPath -Force -ErrorAction SilentlyContinue
        if ($Purge) { Remove-Item -LiteralPath $script:DataDir -Recurse -Force -ErrorAction SilentlyContinue }
    }
    if (-not $dry) { & (Join-Path $work 'verify-clean.ps1'); if ($LASTEXITCODE -ne 0) { Write-Warning 'leftovers remain (see above)' } }
} finally { if (-not $dry -and (Test-Path $work)) { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue } }
Write-Step 'uninstalled'
