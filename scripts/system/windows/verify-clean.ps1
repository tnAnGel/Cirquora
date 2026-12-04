<#
.SYNOPSIS  Verify nothing of Cirquora system mode remains (read-only). Exit 0 = clean, 1 = leftovers.
.PARAMETER RuntimeOnly  Only live network state (WFP filters, adapters, routes, DNS) + persisted plan; use after restore.
#>
[CmdletBinding()]
param([switch]$RuntimeOnly, [switch]$DryRun)
$ErrorActionPreference = 'Continue'
. (Join-Path $PSScriptRoot 'common.ps1')
$bad = 0
function Fail([string]$m) { Write-Host "LEFTOVER: $m"; $script:bad = 1 }
function Ok([string]$m) { Write-Host "ok: no $m" }
if ($DryRun) { Write-Host '+ netsh wfp show filters; Get-NetAdapter -IncludeHidden; Get-NetRoute; Get-DnsClientServerAddress; Get-Service; Test-Path'; exit 0 }
if (-not (Test-Admin)) { Write-Error 'run elevated: WFP filters cannot be enumerated otherwise (a false clean would be worse)'; exit 2 }

# WFP: filters/provider/sublayer of ours carry "Cirquora" in their name (BACKENDS.md: fixed GUIDs and names).
$wfp = Join-Path ([IO.Path]::GetTempPath()) ('cq-wfp-' + [guid]::NewGuid().ToString('N') + '.xml')
try {
    & netsh.exe wfp show filters file=$wfp verbose=off | Out-Null
    if (Test-Path -LiteralPath $wfp) {
        if (Select-String -LiteralPath $wfp -Pattern 'Cirquora' -Quiet) { Fail 'WFP filter/provider/sublayer named Cirquora' } else { Ok 'WFP objects' }
    } else { Write-Warning 'could not dump WFP filters (BFE stopped?)' }
} finally { Remove-Item -LiteralPath $wfp -Force -ErrorAction SilentlyContinue }

$ad = @(Get-NetAdapter -IncludeHidden -ErrorAction SilentlyContinue | Where-Object { $_.Name -like 'cirquora*' })
if ($ad.Count) { Fail ("Wintun/TUN adapter: " + (($ad | ForEach-Object Name) -join ', ')) } else { Ok 'Cirquora adapter' }
$rt = @(Get-NetRoute -ErrorAction SilentlyContinue | Where-Object { $_.InterfaceAlias -like 'cirquora*' })
if ($rt.Count) { Fail "$($rt.Count) route(s) via a Cirquora interface" } else { Ok 'Cirquora route' }
$dns = @(Get-DnsClientServerAddress -ErrorAction SilentlyContinue | Where-Object { $_.InterfaceAlias -like 'cirquora*' -and $_.ServerAddresses.Count })
if ($dns.Count) { Fail 'DNS servers set on a Cirquora interface' } else { Ok 'DNS override' }
if (Test-Path -LiteralPath (Join-Path $script:StateDir 'protection.json')) { Fail 'persisted protection plan (would re-arm at boot)' } else { Ok 'persisted plan' }
if (Test-Path -LiteralPath (Join-Path $script:StateDir 'resolv.saved')) { Fail 'saved resolver backup' }

if (-not $RuntimeOnly) {
    if (Test-ServiceExists) { Fail "service $script:ServiceName" } else { Ok "service $script:ServiceName" }
    foreach ($p in $script:InstallDir, $script:StateDir, $script:ConfigPath) {
        if (Test-Path -LiteralPath $p) { Fail "path $p" } else { Ok "path $p" }
    }
    if (Test-Path -LiteralPath (Join-Path $env:SystemRoot 'System32\wintun.dll')) { Fail 'wintun.dll in System32' }
    if (Test-Path -LiteralPath $script:DataDir) { Write-Warning "$script:DataDir still exists (removed only with uninstall -Purge)" }
    $drv = @(Get-CimInstance Win32_SystemDriver -ErrorAction SilentlyContinue | Where-Object { $_.Name -like 'wintun*' -or $_.Name -like 'cirquora*' })
    if ($drv.Count) { Fail ('driver: ' + (($drv | ForEach-Object Name) -join ', ')) } else { Ok 'wintun/cirquora kernel driver' }
}
if ($bad) { Write-Host 'NOT CLEAN: see LEFTOVER lines above'; exit 1 }
Write-Host 'CLEAN: nothing of Cirquora system mode remains'; exit 0
