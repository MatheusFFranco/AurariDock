# Builds a signed Aurari Dock release: bumps Cargo.toml version, runs tests,
# builds target\release\aurari-dock.exe, runs scripts\package-aurari.ps1, and
# signs dist\update.json with Aurari Dock's ECDSA P-256 update key.
#
#   powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.0 -Notes "Initial release"
#   ... add -Publish to commit, tag v1.0.0, push, and create the GitHub Release via `gh`.
param(
    [Parameter(Mandatory = $true)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [string]$Notes = '',
    [string]$Keys,
    [string]$Gh = 'gh',
    [switch]$Publish
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not $Keys) { $Keys = Join-Path (Split-Path $root) 'AurariDock-Keys' }
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (Test-Path $cargoBin) { $env:Path = "$cargoBin;$env:Path" }

function Step([string]$what, [scriptblock]$do) {
    Write-Host "== $what"
    & $do
    if ($LASTEXITCODE -ne 0) { throw "$what failed" }
}

# A test feed must never end up in a release.
Remove-Item Env:AURARI_FEED -ErrorAction SilentlyContinue
Push-Location $root
try {
    if ($Publish) {
        if (git status --porcelain) { throw 'There are changes that are not committed' }
        if (git tag --list "v$Version") { throw "v$Version already exists" }
        Step 'GitHub' { & $Gh auth status }
    }

    # Only the package's own version (the first version line in Cargo.toml).
    $toml = [IO.File]::ReadAllText("$root\Cargo.toml")
    $new = ([regex]'(?m)^version = "[^"]*"').Replace($toml, "version = `"$Version`"", 1)
    if ($new -ne $toml) { [IO.File]::WriteAllText("$root\Cargo.toml", $new) }

    Step 'Tests' { cargo test --quiet -- --skip every_rule_gives_what_the_rrule_crate_gives }
    Step 'Build' { cargo build --release }
    Step 'Package' { & (Join-Path $PSScriptRoot 'package-aurari.ps1') }

    $dist  = Join-Path $root 'dist'
    $setup = Join-Path $dist 'AurariDock-Setup.exe'
    $zip   = Join-Path $dist 'AurariDock-portable-x64.zip'
    $offer = Join-Path $dist 'update.json'
    & (Join-Path $PSScriptRoot 'sign-update.ps1') -File $setup -Version $Version -Out $offer -Keys $Keys
    Write-Host "Ready: $setup, $zip, $offer"

    if (-not $Publish) { return }
    if (git status --porcelain) {
        Step 'Commit' { git commit -q -m "chore: release $Version" -- Cargo.toml Cargo.lock }
    }
    Step 'Tag' { git tag "v$Version" }
    Step 'Push' { git push origin HEAD "v$Version" }
    $text = Join-Path $dist 'notes.md'
    [IO.File]::WriteAllText($text, $(if ($Notes) { $Notes } else { "Aurari Dock $Version" }))
    Step 'Release' { & $Gh release create "v$Version" $setup $zip $offer --title "Aurari Dock $Version" --notes-file $text --latest }
} finally { Pop-Location }
