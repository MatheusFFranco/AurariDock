# Packages Aurari Dock from target\release\aurari-dock.exe:
#   1. Installs the app-manifest-patched executable into app\aurari-dock.exe
#      (packageName="AurariDock.Personal" so Windows Package Identity & Notifications work).
#   2. Generates dist\AurariDock-Setup.exe (installer binary with AurariDock.SetupApp)
#      and dist\AurariDock-portable-x64.zip (portable app + MIT license notices).
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$src  = Join-Path $root 'target\release\aurari-dock.exe'
if (-not (Test-Path $src)) {
    throw "Release binary not found: $src (run cargo build --release first)"
}

function ConvertTo-AppBinary([byte[]]$Bytes) {
    $find = [System.Text.Encoding]::ASCII.GetBytes('packageName="AurariDock.SetupApp"')
    $repl = [System.Text.Encoding]::ASCII.GetBytes('packageName="AurariDock.Personal"')
    if ($find.Length -ne $repl.Length) { throw "Manifest token length mismatch" }

    $hits = New-Object 'System.Collections.Generic.List[int]'
    $limit = $Bytes.Length - $find.Length
    for ($i = 0; $i -le $limit; $i++) {
        if ($Bytes[$i] -ne $find[0]) { continue }
        $match = $true
        for ($j = 1; $j -lt $find.Length; $j++) {
            if ($Bytes[$i + $j] -ne $find[$j]) { $match = $false; break }
        }
        if ($match) { $hits.Add($i) }
    }
    if ($hits.Count -ne 1) {
        throw "Expected exactly 1 AurariDock.SetupApp manifest entry, found $($hits.Count)"
    }
    $out = [byte[]]$Bytes.Clone()
    [Array]::Copy($repl, 0, $out, $hits[0], $repl.Length)
    return ,$out
}

$rawBytes = [System.IO.File]::ReadAllBytes($src)
$appBytes = ConvertTo-AppBinary $rawBytes

# 1. Update local running folder (D:\Projetos\aurari-dock\app\aurari-dock.exe)
$appDir = Join-Path $root 'app'
$appExe = Join-Path $appDir 'aurari-dock.exe'
New-Item -ItemType Directory -Force -Path $appDir | Out-Null
foreach ($doc in @('LICENSE', 'THIRD_PARTY_LICENSES.md')) {
    $docPath = Join-Path $root $doc
    if (Test-Path $docPath) { Copy-Item -Force $docPath $appDir }
}
$appUpdated = $false
$writtenExe = $appExe
try {
    [System.IO.File]::WriteAllBytes($appExe, $appBytes)
    $appUpdated = $true
} catch {
    $written = $false
    foreach ($candidate in @('aurari-dock.new.exe', 'aurari-dock.staged.exe')) {
        $stagedExe = Join-Path $appDir $candidate
        try {
            [System.IO.File]::WriteAllBytes($stagedExe, $appBytes)
            $writtenExe = $stagedExe
            $written = $true
            Write-Warning "app\aurari-dock.exe is currently running; staged updated binary at $stagedExe"
            break
        } catch {
            continue
        }
    }
    if (-not $written) { throw }
}

# Clean leftover pre-Fase-1 screentime file if present
$oldScreenTime = Join-Path $appDir 'data\screentime.json'
if (Test-Path $oldScreenTime) {
    Remove-Item -Force $oldScreenTime -ErrorAction SilentlyContinue
}

# 2. Build dist\ artifacts
$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null

$setupExe = Join-Path $dist 'AurariDock-Setup.exe'
Copy-Item -Force $src $setupExe

$stage = Join-Path $dist '_portable_stage\AurariDock'
Remove-Item -Recurse -Force (Join-Path $dist '_portable_stage') -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $stage | Out-Null
[System.IO.File]::WriteAllBytes((Join-Path $stage 'aurari-dock.exe'), $appBytes)
foreach ($doc in @('LICENSE', 'THIRD_PARTY_LICENSES.md')) {
    $docPath = Join-Path $root $doc
    if (Test-Path $docPath) { Copy-Item -Force $docPath $stage }
}

$zipPath = Join-Path $dist 'AurariDock-portable-x64.zip'
Remove-Item -Force $zipPath -ErrorAction SilentlyContinue
Compress-Archive -Path $stage -DestinationPath $zipPath -CompressionLevel Optimal
Remove-Item -Recurse -Force (Join-Path $dist '_portable_stage')

if ($appUpdated) {
    Write-Host ("Updated app : {0} ({1:N2} MB, manifest=AurariDock.Personal)" -f $appExe, ((Get-Item $appExe).Length / 1MB))
} else {
    Write-Host ("Staged app  : {0} ({1:N2} MB, manifest=AurariDock.Personal — close running dock to swap)" -f $writtenExe, ((Get-Item $writtenExe).Length / 1MB))
}
Write-Host ("Setup exe   : {0} ({1:N2} MB, manifest=AurariDock.SetupApp)" -f $setupExe, ((Get-Item $setupExe).Length / 1MB))
Write-Host ("Portable zip: {0} ({1:N2} MB)" -f $zipPath, ((Get-Item $zipPath).Length / 1MB))
