# Shared helpers (dot-sourced). Windows PowerShell 5.1 and PowerShell 7 compatible.
Set-StrictMode -Version 2.0
$script:ServiceName = 'CirquoraNetd'
$script:InstallDir  = Join-Path $env:ProgramFiles 'Cirquora'
$script:DataDir     = Join-Path $env:ProgramData  'Cirquora'
$script:StateDir    = Join-Path $script:DataDir   'netd'
$script:ConfigPath  = Join-Path $script:DataDir   'netd.json'
$script:ServiceConfigPath = Join-Path $script:DataDir 'service.json'
# Privilege separation: three distinct identities. The helper runs as SYSTEM; the controller (gateway) and the
# engine run as VIRTUAL service accounts (NT SERVICE\<service name>), each with its own SID, no password, no logon.
$script:GatewayServiceName = 'CirquoraGateway'
$script:EngineServiceName  = 'CirquoraEngine'

function Write-Step([string]$Message) { Write-Host "== $Message" }
function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    return ([Security.Principal.WindowsPrincipal]$id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}
function Assert-Admin([bool]$DryRun) {
    if (-not $DryRun -and -not (Test-Admin)) { throw 'Run from an elevated prompt (Run as administrator).' }
}
# Invoke-Step 'text' { scriptblock }  -- prints "+ text" and runs the block only when not a dry run.
function Invoke-Step([bool]$DryRun, [string]$Text, [scriptblock]$Block) {
    Write-Host "+ $Text"
    if (-not $DryRun) { & $Block }
}
function Invoke-Native([string]$File, [string[]]$ArgList) {
    # Native exe with an argument ARRAY (no shell, no string concatenation).
    & $File @ArgList
    if ($LASTEXITCODE -ne 0) { throw "$File $($ArgList -join ' ') failed with exit code $LASTEXITCODE" }
}
function Find-Restore([string]$Hint) {
    $c = @($Hint, (Join-Path $script:InstallDir 'cirquora-restore.exe'),
           (Join-Path $PSScriptRoot 'cirquora-restore.exe'),
           (Join-Path (Split-Path $PSScriptRoot -Parent) 'cirquora-restore.exe')) | Where-Object { $_ }
    foreach ($p in $c) { if (Test-Path -LiteralPath $p -PathType Leaf) { return $p } }
    return $null
}
function Test-ServiceExists { return [bool](Get-Service -Name $script:ServiceName -ErrorAction SilentlyContinue) }

# ---- protected-location checks -------------------------------------------------------------------------
$script:TrustedSids = @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
$script:WriteBits = [Security.AccessControl.FileSystemRights]'WriteData, AppendData, WriteExtendedAttributes, WriteAttributes, Delete, DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership, CreateFiles, CreateDirectories'
# $null when `$Path` can only be changed by SYSTEM / Administrators / TrustedInstaller (the DACL is checked, not the path),
# else the reason. Reparse points are refused.
function Test-AdminOnlyAcl([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { return "$Path is a reparse point" }
    $acl = Get-Acl -LiteralPath $Path
    $owner = $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value
    if ($script:TrustedSids -notcontains $owner) { return "$Path is owned by $owner" }
    foreach ($r in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        if ($r.AccessControlType -ne 'Allow') { continue }
        if ($r.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) { continue }
        if ($script:TrustedSids -contains $r.IdentityReference.Value) { continue }
        if (($r.FileSystemRights -band $script:WriteBits) -ne 0) { return "$Path grants write access to $($r.IdentityReference.Value)" }
    }
    return $null
}
# Program Files itself and every directory down to `$Path` must be admin-only; `$Path` must be under Program Files
# (a per-machine installation). Throws with the reason otherwise.
function Assert-ProtectedChain([string]$Path) {
    $pf = [Environment]::GetFolderPath('ProgramFiles')
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\')
    if (-not ($full -eq $pf -or $full.StartsWith($pf + '\', [StringComparison]::OrdinalIgnoreCase))) {
        throw "'$full' is not under '$pf': the helper can only be installed from a per-machine (Program Files) location, never from a folder a user can change"
    }
    $cur = $pf
    $why = Test-AdminOnlyAcl $cur; if ($why) { throw "refusing: $why" }
    if ($full.Length -gt $pf.Length) {
        foreach ($part in $full.Substring($pf.Length).Trim('\').Split('\')) {
            $cur = Join-Path $cur $part
            $why = Test-AdminOnlyAcl $cur; if ($why) { throw "refusing: $why" }
        }
    }
}
function Get-AccountSid([string]$Account) {
    return (New-Object Security.Principal.NTAccount($Account)).Translate([Security.Principal.SecurityIdentifier]).Value
}
