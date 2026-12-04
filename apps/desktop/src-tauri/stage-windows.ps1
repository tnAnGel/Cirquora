# Constant elevated stager of the helper installer (Windows UAC). Embedded into the app (`include_str!`) and run as
# `powershell -EncodedCommand`; the app prepends the data literals ($Src, $User, $Kind, $Script, $Entries). It is
# NEVER read from the bundle.
#
# The installer must not elevate files that a user-level process could replace between the hash check and
# the run. Here the ELEVATED process (1) refuses unless the app is installed per-machine under Program Files and
# every path component from Program Files down to the bundle is admin-only writable (DACL checked, not the path),
# (2) copies every listed file into a fresh directory under Program Files (admin-only by inheritance, verified),
# (3) verifies the SHA-256 of the COPY against the hashes baked into the app, (4) runs the installer from the copy.
$ErrorActionPreference = 'Stop'
function Fail([int]$code, [string]$msg) { [Console]::Error.WriteLine("cirquora-stage: $msg"); exit $code }

$pf = [Environment]::GetFolderPath('ProgramFiles')
$srcFull = [IO.Path]::GetFullPath($Src).TrimEnd('\')
if (-not $srcFull.StartsWith($pf + '\', [StringComparison]::OrdinalIgnoreCase)) {
    Fail 20 ("this copy of Cirquora is not installed for all users (it is under '$srcFull', not under '$pf'). " +
        "The whole-system helper can only be installed from a per-machine installation: reinstall Cirquora for all users (Program Files).")
}

$trusted = @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
$writeBits = [Security.AccessControl.FileSystemRights]'WriteData, AppendData, WriteExtendedAttributes, WriteAttributes, Delete, DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership, CreateFiles, CreateDirectories'
function Test-AdminOnly([string]$path) {
    $item = Get-Item -LiteralPath $path -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { return "$path is a reparse point" }
    $acl = Get-Acl -LiteralPath $path
    $owner = $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value
    if ($trusted -notcontains $owner) { return "$path is owned by $owner" }
    foreach ($r in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        if ($r.AccessControlType -ne 'Allow') { continue }
        if ($r.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) { continue }
        if ($trusted -contains $r.IdentityReference.Value) { continue }
        if (($r.FileSystemRights -band $writeBits) -ne 0) {
            return "$path grants write access to $($r.IdentityReference.Value)"
        }
    }
    return $null
}
# Program Files itself and every directory down to the bundle.
$chain = @($pf)
$rest = $srcFull.Substring($pf.Length).Trim('\').Split('\')
$cur = $pf
foreach ($part in $rest) { $cur = Join-Path $cur $part; $chain += $cur }
foreach ($d in $chain) { $why = Test-AdminOnly $d; if ($why) { Fail 21 "refusing to install from a location a user could change: $why" } }

$rootDir = Join-Path $pf 'Cirquora'
if (-not (Test-Path -LiteralPath $rootDir)) { New-Item -ItemType Directory -Path $rootDir | Out-Null }
$stageRoot = Join-Path $rootDir 'stage'
if (-not (Test-Path -LiteralPath $stageRoot)) { New-Item -ItemType Directory -Path $stageRoot | Out-Null }
$stage = Join-Path $stageRoot ([guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    foreach ($d in @($rootDir, $stageRoot, $stage)) { $why = Test-AdminOnly $d; if ($why) { Fail 22 "the staging directory is not admin-only: $why" } }
    $found = $false
    foreach ($e in $Entries) {
        $i = $e.IndexOf(':')
        $h = $e.Substring(0, $i); $rel = $e.Substring($i + 1)
        if ($rel -notmatch '^[A-Za-z0-9._/-]+$' -or $rel -match '\.\.' -or $rel.StartsWith('/') -or $h -notmatch '^[0-9a-fA-F]{64}$') { Fail 65 "unsafe manifest entry: $e" }
        $from = Join-Path $srcFull ($rel -replace '/', '\')
        $to = Join-Path $stage ($rel -replace '/', '\')
        New-Item -ItemType Directory -Force -Path (Split-Path $to) | Out-Null
        if ((Get-Item -LiteralPath $from -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { Fail 66 "$rel is a link" }
        Copy-Item -LiteralPath $from -Destination $to
        if ((Get-Item -LiteralPath $to -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { Fail 66 "$rel copied as a link" }
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $to).Hash -ne $h.ToUpperInvariant()) { Fail 67 "$rel does not match the recorded hash" }
        if ($rel -eq $Script) { $found = $true }
    }
    if (-not $found) { Fail 65 'the installer script is not in the manifest' }
    $installer = Join-Path $stage ($Script -replace '/', '\')
    $ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    if ($Kind -eq 'install') {
        & $ps -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $installer -User $User -BinDir (Join-Path $stage 'bin')
    } else {
        & $ps -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $installer -Yes
    }
    $rc = $LASTEXITCODE
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
exit $rc
