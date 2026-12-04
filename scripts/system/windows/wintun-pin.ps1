<#
.SYNOPSIS
  Print the SHA-256 of a wintun.dll in the form to paste into crates/cirquora-netd/src/windows/pin.rs (WINTUN_PINS).
.DESCRIPTION
  Build-time check; changes nothing. The pin table in the repository is empty on purpose: cirquora-netd refuses to create the
  Wintun adapter until the DLL obtained from https://www.wintun.net/ has been checked and pinned.
.PARAMETER Dll   Path of wintun.dll.
.PARAMETER Arch  Optional x86_64 or aarch64; a mismatch with the PE header is an error.
#>
param([Parameter(Mandatory)][string]$Dll, [ValidateSet('x86_64', 'aarch64', '')][string]$Arch = '')
$ErrorActionPreference = 'Stop'
$item = Get-Item -LiteralPath $Dll
if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "refusing a link: $Dll" }
if ($item.Length -gt 4MB) { throw "refusing: $($item.Length) bytes > 4 MiB (the helper refuses such a file too)" }
$b = [IO.File]::ReadAllBytes($item.FullName)
if ($b[0] -ne 0x4D -or $b[1] -ne 0x5A) { throw 'not a PE file (no MZ header)' }
$off = [BitConverter]::ToUInt32($b, 0x3c)
if ($b[$off] -ne 0x50 -or $b[$off + 1] -ne 0x45 -or $b[$off + 2] -ne 0 -or $b[$off + 3] -ne 0) { throw 'bad PE signature' }
$m = [BitConverter]::ToUInt16($b, $off + 4)
$detected = switch ($m) { 0x8664 { 'x86_64' } 0xAA64 { 'aarch64' } default { throw ('unsupported PE machine type 0x{0:x4}' -f $m) } }
if ($Arch -and $Arch -ne $detected) { throw "architecture mismatch: the DLL is $detected, you asked for $Arch" }
$sum = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
$sig = Get-AuthenticodeSignature -LiteralPath $item.FullName
Write-Host "file:      $($item.FullName)"
Write-Host "size:      $($item.Length) bytes"
Write-Host "machine:   $detected"
Write-Host "signature: $($sig.Status) ($($sig.SignerCertificate.Subject))"
Write-Host "sha256:    $sum"
Write-Host ''
Write-Host '1. Compare the hash with the one published for the release you downloaded from https://www.wintun.net/ (signer must be WireGuard LLC).'
Write-Host '2. Paste into crates/cirquora-netd/src/windows/pin.rs, inside WINTUN_PINS:'
Write-Host ''
Write-Host "    (`"$detected`", `"$sum`"),"
Write-Host ''
Write-Host '3. Rebuild cirquora-netd for that target; ship the same DLL with a wintun.dll.sha256 file containing the hash.'
