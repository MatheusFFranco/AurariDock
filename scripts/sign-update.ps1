# Describes a setup file for the app's updater, signed with Aurari Dock's
# ECDSA P-256 update key (see make-keys.ps1). The app refuses anything that
# doesn't match res\update-key.txt.
#
# Reads the private key from $env:AURARI_UPDATE_KEY (base64, used in CI) or
# from $Keys\update-key.txt (default: ..\AurariDock-Keys\update-key.txt).
param(
    [Parameter(Mandatory)][string]$File,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Out,
    [string]$Keys
)
$ErrorActionPreference = 'Stop'
if (-not $Keys) { $Keys = Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'AurariDock-Keys' }
$size = (Get-Item $File).Length
$hash = (Get-FileHash $File -Algorithm SHA256).Hash.ToLower()

$rawKey = if ($env:AURARI_UPDATE_KEY -and $env:AURARI_UPDATE_KEY.Trim()) {
    $env:AURARI_UPDATE_KEY.Trim()
} else {
    $keyFile = Join-Path $Keys 'update-key.txt'
    if (-not (Test-Path $keyFile)) { throw "Update private key not found at $keyFile (and AURARI_UPDATE_KEY is empty)" }
    [IO.File]::ReadAllText($keyFile).Trim()
}

$blob = [Convert]::FromBase64String($rawKey)
$key = [Security.Cryptography.CngKey]::Import($blob, [Security.Cryptography.CngKeyBlobFormat]::EccPrivateBlob)
# With another key, every installed copy would refuse the update.
$public = ($key.Export([Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob)[8..71] | ForEach-Object { $_.ToString('x2') }) -join ''
$expected = [IO.File]::ReadAllText((Join-Path (Split-Path $PSScriptRoot) 'res\update-key.txt')).Trim()
if ($public -ne $expected) { throw "The provided update key doesn't match res\update-key.txt" }

$ecdsa = New-Object Security.Cryptography.ECDsaCng($key)
$ecdsa.HashAlgorithm = [Security.Cryptography.CngAlgorithm]::Sha256
# Must match `signed_text` in src/update/offer.rs.
$text = [Text.Encoding]::UTF8.GetBytes("Aurari Dock update`n$Version`n$size`n$hash")
$signature = ($ecdsa.SignData($text) | ForEach-Object { $_.ToString('x2') }) -join ''
[IO.File]::WriteAllText($Out, "{`"version`":`"$Version`",`"size`":$size,`"sha256`":`"$hash`",`"signature`":`"$signature`"}`n")
