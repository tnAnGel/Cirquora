<#
.SYNOPSIS
  Install the Cirquora network helper as a Windows service (kill switch owner). Idempotent.
.DESCRIPTION
  PRIVILEGE SEPARATION: three distinct identities. The helper runs as SYSTEM; the CONTROLLER (gateway,
  `cirquora-gateway.exe`) runs as the virtual service account NT SERVICE\CirquoraGateway and is the helper's only peer
  (netd.json allowed_sids); the ENGINE (`cirquora-daemon.exe --system-service`) runs as NT SERVICE\CirquoraEngine and is the
  only exempt identity (netd.json engine_app_paths = its exe under Program Files). The installing user is only a user of the
  service (service.json user_sids). The bundle and the binaries are placed under %ProgramFiles%\Cirquora (admin-only ACL)
  BEFORE any hash check, the DACL of every path component is verified, and the installer refuses otherwise.
  Run from an elevated prompt (the app's installer or `install.bat`). Steps: copy files into
  %ProgramFiles%\Cirquora (ACL: only Administrators/SYSTEM can write: DLL hijack protection), verify and place
  wintun.dll, write %ProgramData%\Cirquora\netd.json (allowed SID = installing user), create service
  CirquoraNetd (Automatic, NOT delayed: must be up before the network, depends on BFE), failure actions
  restart, service SID unrestricted (used by the relay-egress exemption), start it.
.PARAMETER User     Account allowed to control the helper (default: the invoking user).
.PARAMETER BinDir   Directory with cirquora-netd.exe, cirquora-restore.exe and wintun.dll (+ wintun.dll.sha256).
.PARAMETER ServiceArgs  Arguments of the service binary (default `service run`: the SCM entry of cirquora-netd.exe, which re-arms
                the persisted kill switch FAIL-CLOSED before it reports Running).
.PARAMETER DryRun   Print each step, change nothing.
#>
[CmdletBinding()]
param(
    [string]$User = $env:USERNAME,
    [string]$BinDir = $PSScriptRoot,
    [string[]]$ServiceArgs = @('service', 'run'),
    [switch]$SkipWintunHashCheck,
    [switch]$ResetConfig,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'common.ps1')
Assert-Admin $DryRun.IsPresent
$dry = $DryRun.IsPresent

foreach ($f in 'cirquora-netd.exe', 'cirquora-restore.exe', 'wintun.dll', 'cirquora-gateway.exe', 'cirquora-daemon.exe') {
    if (-not (Test-Path -LiteralPath (Join-Path $BinDir $f))) { throw "missing $f in $BinDir (the privilege-separated service needs the helper, the gateway and the daemon)" }
}

# ---- 1. protected location FIRST -------------------------------------------------------------------------
Write-Step 'protected install directory (before any hash check)'
$aclSystem = '*S-1-5-18:(OI)(CI)F'; $aclAdmins = '*S-1-5-32-544:(OI)(CI)F'; $aclUsersRx = '*S-1-5-32-545:(OI)(CI)RX'
Invoke-Step $dry "New-Item -ItemType Directory $script:InstallDir, $script:DataDir, $script:StateDir" {
    foreach ($d in $script:InstallDir, $script:DataDir, $script:StateDir) { New-Item -ItemType Directory -Force -Path $d | Out-Null }
}
# Install dir: SYSTEM + Administrators full control, Users read/execute; no inheritance from the parent.
Invoke-Step $dry "icacls $script:InstallDir /inheritance:r /grant:r SYSTEM:F Administrators:F Users:RX" {
    Invoke-Native 'icacls.exe' @($script:InstallDir, '/inheritance:r', '/grant:r', $aclSystem, $aclAdmins, $aclUsersRx)
}
# Data and state: SYSTEM + Administrators only (the plan file must not be readable or writable by users).
Invoke-Step $dry "icacls $script:DataDir (includes state dir) /inheritance:r /grant:r SYSTEM:F Administrators:F" {
    Invoke-Native 'icacls.exe' @($script:DataDir, '/inheritance:r', '/grant:r', $aclSystem, $aclAdmins)
}
Invoke-Step $dry "verify the DACL of Program Files and every component down to $script:InstallDir is admin-only (refuse otherwise)" {
    Assert-ProtectedChain $script:InstallDir
}
# Copy everything that will be installed into the protected directory, then work ONLY on the copy (hash check included).
$incoming = Join-Path $script:InstallDir 'incoming'
Invoke-Step $dry "copy the binaries from $BinDir into $incoming and verify the copy's location" {
    if (Test-Path -LiteralPath $incoming) { Remove-Item -LiteralPath $incoming -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $incoming | Out-Null
    foreach ($f in Get-ChildItem -LiteralPath $BinDir -File) { Copy-Item -LiteralPath $f.FullName -Destination $incoming -Force }
    Assert-ProtectedChain $incoming
}
if (-not $dry) { $BinDir = $incoming }

Write-Step 'identities (user, controller, engine)'
$sid = $null
if ($dry -and -not (Test-Admin)) {
    try { $sid = (New-Object Security.Principal.NTAccount($User)).Translate([Security.Principal.SecurityIdentifier]).Value } catch { $sid = '<SID of ' + $User + '>' }
} else {
    $sid = (New-Object Security.Principal.NTAccount($User)).Translate([Security.Principal.SecurityIdentifier]).Value
}
Write-Host "interactive user SID: $sid"

Write-Step 'wintun.dll verification (on the copy in the protected directory)'
$wintun = Join-Path $BinDir 'wintun.dll'
$hashFile = "$wintun.sha256"
if ($SkipWintunHashCheck) {
    Write-Warning 'Wintun hash check skipped (development only)'
} elseif (-not (Test-Path -LiteralPath $hashFile)) {
    throw "no ${hashFile}: ship the pinned SHA-256 of the exact wintun.dll next to it (or pass -SkipWintunHashCheck for development)"
} else {
    Write-Host "+ Get-FileHash $wintun -Algorithm SHA256  (must equal the pinned value in $hashFile)"
    $expected = ((Get-Content -LiteralPath $hashFile -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash -LiteralPath $wintun -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expected -ne $actual) { throw "wintun.dll hash mismatch: expected $expected, got $actual" }
    Write-Host 'wintun.dll SHA-256 matches the pinned value'
}
Write-Host "+ Get-AuthenticodeSignature wintun.dll  (must be Valid, signer WireGuard LLC)"
$sig = Get-AuthenticodeSignature -LiteralPath $wintun
if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'WireGuard LLC') {
    if ($SkipWintunHashCheck) { Write-Warning "wintun.dll signature: $($sig.Status)" } else { throw "wintun.dll Authenticode check failed: $($sig.Status)" }
}
# The machine type must match cirquora-netd.exe; PE header check for x64 / ARM64.
$bytes = [IO.File]::ReadAllBytes($wintun)
$pe = [BitConverter]::ToInt32($bytes, 0x3C); $machine = [BitConverter]::ToUInt16($bytes, $pe + 4)
$arch = switch ($machine) { 0x8664 { 'x64' } 0xAA64 { 'arm64' } 0x14c { 'x86' } default { "0x$('{0:x}' -f $machine)" } }
Write-Host "wintun.dll machine type: $arch"

Write-Step 'files'
foreach ($f in 'cirquora-netd.exe', 'cirquora-restore.exe', 'cirquora-gateway.exe', 'cirquora-daemon.exe', 'cirquora-svc-check.exe', 'wintun.dll', 'RESTORE.txt') {
    $src = Join-Path $BinDir $f
    if (-not (Test-Path -LiteralPath $src)) { continue }
    $dst = Join-Path $script:InstallDir $f
    # Replace via a temp name + Move-Item -Force: a running service keeps its mapped image; a locked exe is handled
    # by renaming the old one first (Windows allows renaming a running exe).
    Invoke-Step $dry "copy $f -> $dst (atomic replace)" {
        $tmp = "$dst.new"; Copy-Item -LiteralPath $src -Destination $tmp -Force
        if (Test-Path -LiteralPath $dst) { Move-Item -LiteralPath $dst -Destination "$dst.old" -Force }
        Move-Item -LiteralPath $tmp -Destination $dst -Force
        Remove-Item -LiteralPath "$dst.old" -Force -ErrorAction SilentlyContinue
    }
}
foreach ($f in 'common.ps1', 'install.ps1', 'uninstall.ps1', 'restore.ps1', 'verify-clean.ps1', 'update.ps1') {
    $src = Join-Path $PSScriptRoot $f
    if (Test-Path -LiteralPath $src) { Invoke-Step $dry "copy script $f" { Copy-Item -LiteralPath $src -Destination (Join-Path $script:InstallDir $f) -Force } }
}

Write-Step 'config (netd.json: allowed = controller, pin = engine path; service.json: the three roles)'
$gwSid = $null; $engSid = $null
$engExe = Join-Path $script:InstallDir 'cirquora-daemon.exe'
$gwExe = Join-Path $script:InstallDir 'cirquora-gateway.exe'
# The virtual service accounts exist (and resolve to SIDs) once their services are registered; register them first.
function Register-VirtualService([string]$Name, [string]$Display, [string]$Bin, [string]$Obj) {
    if ($dry -or -not (Get-Service -Name $Name -ErrorAction SilentlyContinue)) {
        Invoke-Step $dry "New-Service -Name $Name -BinaryPathName '$Bin' -StartupType Manual -DisplayName '$Display'   (obj= $Obj, a virtual account: no password, no logon)" {
            New-Service -Name $Name -BinaryPathName $Bin -StartupType Manual -DisplayName $Display | Out-Null
        }
    } else {
        Invoke-Step $dry "sc.exe config $Name binPath= '$Bin'" { Invoke-Native 'sc.exe' @('config', $Name, 'binPath=', $Bin) }
    }
    Invoke-Step $dry "sc.exe config $Name obj= `"$Obj`"" { Invoke-Native 'sc.exe' @('config', $Name, 'obj=', $Obj) }
    Invoke-Step $dry "sc.exe sidtype $Name unrestricted" { Invoke-Native 'sc.exe' @('sidtype', $Name, 'unrestricted') }
}
$gwBin = '"' + $gwExe + '" --service-config "' + $script:ServiceConfigPath + '"'
$engBin = '"' + $engExe + '" --system-service --service-config "' + $script:ServiceConfigPath + '" --data-dir "' + (Join-Path $script:DataDir 'engine') + '"'
Register-VirtualService $script:GatewayServiceName 'Cirquora controller (gateway)' $gwBin ('NT SERVICE\' + $script:GatewayServiceName)
Register-VirtualService $script:EngineServiceName 'Cirquora whole-system engine' $engBin ('NT SERVICE\' + $script:EngineServiceName)
if ($dry) {
    $gwSid = '<SID of NT SERVICE\' + $script:GatewayServiceName + '>'; $engSid = '<SID of NT SERVICE\' + $script:EngineServiceName + '>'
} else {
    $gwSid = Get-AccountSid ('NT SERVICE\' + $script:GatewayServiceName)
    $engSid = Get-AccountSid ('NT SERVICE\' + $script:EngineServiceName)
    if (($gwSid -ieq $engSid) -or ($sid -ieq $gwSid) -or ($sid -ieq $engSid)) { throw 'controller, engine and user must be three different accounts' }
}
Write-Host "controller SID: $gwSid ; engine SID: $engSid ; engine path (pinned): $engExe"
# Engine data directory: only the engine account (and SYSTEM/Administrators).
Invoke-Step $dry "icacls engine data dir: SYSTEM, Administrators and NT SERVICE\$($script:EngineServiceName) only" {
    $ed = Join-Path $script:DataDir 'engine'; New-Item -ItemType Directory -Force -Path $ed | Out-Null
    Invoke-Native 'icacls.exe' @($ed, '/inheritance:r', '/grant:r', $aclSystem, $aclAdmins, ('NT SERVICE\' + $script:EngineServiceName + ':(OI)(CI)M'))
}
if ($dry -or $ResetConfig -or -not (Test-Path -LiteralPath $script:ConfigPath)) {
    # The helper's only peer is the CONTROLLER; the pinned engine identity is the ENGINE executable (under Program Files,
    # admin-only). NEVER the user.
    $cfg = [ordered]@{ allowed_sids = @($gwSid); engine_app_paths = @($engExe); require_off_confirmation = $false; state_dir = $script:StateDir; audit_log = (Join-Path $script:StateDir 'audit.log'); reconcile_secs = 10 }
    Invoke-Step $dry "write $script:ConfigPath (allowed_sids=[$gwSid] = controller, engine_app_paths=[$engExe] = engine)" {
        $cfg | ConvertTo-Json | Set-Content -LiteralPath $script:ConfigPath -Encoding ascii
    }
} else { Write-Host "keeping existing $script:ConfigPath (use -ResetConfig to rewrite)" }
$svcCfg = [ordered]@{ engine_sids = @($engSid); controller_sids = @($gwSid); user_sids = @($sid); engine_app_paths = @($engExe); netd_config = $script:ConfigPath }
Invoke-Step $dry "write $script:ServiceConfigPath (engine_sids=[$engSid] controller_sids=[$gwSid] user_sids=[$sid])" {
    $svcCfg | ConvertTo-Json | Set-Content -LiteralPath $script:ServiceConfigPath -Encoding ascii
    $chk = Join-Path $script:InstallDir 'cirquora-svc-check.exe'
    if (Test-Path -LiteralPath $chk) { Invoke-Native $chk @('config', '--service', $script:ServiceConfigPath) } else { Write-Warning 'cirquora-svc-check.exe not installed: the role invariant was not checked' }
}
Write-Warning 'Windows: the controller/engine services are REGISTERED BUT NOT STARTED (start= demand). The named-pipe transport of the gateway and of the engine IPC is not implemented/verified in this build (see docs/system-mode-windows.md); whole-system mode therefore stays unavailable on Windows until it is.'

Write-Step 'service'
$exe = Join-Path $script:InstallDir 'cirquora-netd.exe'
# One string for the SCM: quoted exe, then the args. Paths contain no user input.
$bin = '"' + $exe + '" ' + ($ServiceArgs -join ' ') + ' --config "' + $script:ConfigPath + '"'
if ($dry -or -not (Test-ServiceExists)) {
    # Automatic = start at boot, NOT Automatic (Delayed Start): the kill switch must exist before the network.
    Invoke-Step $dry "New-Service -Name $script:ServiceName -BinaryPathName '$bin' -StartupType Automatic -DisplayName 'Cirquora network helper'" {
        New-Service -Name $script:ServiceName -BinaryPathName $bin -StartupType Automatic `
            -DisplayName 'Cirquora network helper' -Description 'Privileged helper of Cirquora system mode: firewall (kill switch), routes, TUN.' | Out-Null
    }
} else {
    Invoke-Step $dry "sc.exe config $script:ServiceName binPath= '$bin' start= auto" {
        Invoke-Native 'sc.exe' @('config', $script:ServiceName, 'binPath=', $bin, 'start=', 'auto')
    }
}
# Order: Base Filtering Engine must run (WFP). No dependency on Tcpip/Dhcp: we start BEFORE the network.
Invoke-Step $dry "sc.exe config $script:ServiceName depend= BFE" { Invoke-Native 'sc.exe' @('config', $script:ServiceName, 'depend=', 'BFE') }
Invoke-Step $dry "sc.exe config $script:ServiceName start= auto   (explicitly not delayed-auto)" { Invoke-Native 'sc.exe' @('config', $script:ServiceName, 'start=', 'auto') }
Invoke-Step $dry "sc.exe failure $script:ServiceName reset= 86400 actions= restart/2000/restart/5000/restart/30000" {
    Invoke-Native 'sc.exe' @('failure', $script:ServiceName, 'reset=', '86400', 'actions=', 'restart/2000/restart/5000/restart/30000')
}
# A fail-closed/open boot ends the service with exit code 4/5 (service-specific): the failure actions above retry the re-arm; the
# persistent WFP filters (or the emergency block) stay in place meanwhile. Nothing reports success on a failed re-arm.
Invoke-Step $dry "sc.exe failureflag $script:ServiceName 1   (restart also after non-zero exit)" { Invoke-Native 'sc.exe' @('failureflag', $script:ServiceName, '1') }
Invoke-Step $dry "sc.exe sidtype $script:ServiceName unrestricted   (service SID for the relay-egress exemption)" { Invoke-Native 'sc.exe' @('sidtype', $script:ServiceName, 'unrestricted') }
# Do NOT set a service ACL that lets users stop it; defaults (admins only) are right.
Invoke-Step $dry "Start-Service $script:ServiceName (only if not running: a running helper is never restarted by a re-install)" {
    $s = Get-Service -Name $script:ServiceName
    if ($s.Status -ne 'Running') { Start-Service -Name $script:ServiceName }
}
Invoke-Step $dry "Remove-Item $incoming (the staging copy)" { if (Test-Path -LiteralPath $incoming) { Remove-Item -LiteralPath $incoming -Recurse -Force } }
Write-Step "done. Emergency restore: `"$script:InstallDir\cirquora-restore.exe`" (see RESTORE.txt)"
