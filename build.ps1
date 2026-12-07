#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$OutDir = "$PSScriptRoot\dist",
    [switch]$SkipGpuFixer,
    [switch]$NativeCpu,
    [switch]$LegacyScripts
)

$ErrorActionPreference = 'Stop'

$root = $PSScriptRoot
$src = Join-Path $root 'larp-src'
$tpl = Join-Path $root 'template'
$fixer = Join-Path $root 'larp-gpu-fixer'

$cargoFlags = @()
if ($NativeCpu) {
    $cargoFlags = @('--config', 'target.x86_64-pc-windows-msvc.rustflags=["-Ctarget-cpu=native"]')
}

Push-Location $src
try {
    & cargo @cargoFlags build --locked --release -p larp -p larp-launcher
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build -p larp -p larp-launcher failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

if ($LegacyScripts -and -not $SkipGpuFixer -and (Test-Path -LiteralPath $fixer)) {
    Push-Location $fixer
    try {
        & cargo @cargoFlags build --locked --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build in larp-gpu-fixer failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

$larpExe = Join-Path $src 'target\release\larp.exe'
$launcherExe = Join-Path $src 'target\release\larp-launcher.exe'
$shaderReplace = Join-Path $src 'target\shader-replace'

if (-not (Test-Path -LiteralPath $larpExe)) { throw "Missing built larp.exe: $larpExe" }
if (-not (Test-Path -LiteralPath $launcherExe)) { throw "Missing built larp-launcher.exe: $launcherExe" }
if (-not (Test-Path -LiteralPath $shaderReplace)) { throw "Missing shader-replace directory: $shaderReplace" }

$binDir = Join-Path $OutDir 'bin'
$configDir = Join-Path $OutDir 'config'
New-Item -ItemType Directory -Force -Path $OutDir, $binDir, $configDir | Out-Null

# Clean minimal release layout: single root launcher + LICENSE + config/ + bin/
Copy-Item -LiteralPath $launcherExe -Destination (Join-Path $OutDir 'larp-launcher.exe') -Force
Copy-Item -LiteralPath (Join-Path $src 'LICENSE') -Destination (Join-Path $OutDir 'LICENSE') -Force

$configIni = Join-Path $configDir 'delusionfix.ini'
if (-not (Test-Path -LiteralPath $configIni)) {
    Copy-Item -LiteralPath (Join-Path $tpl 'config\delusionfix.ini') -Destination $configIni
}

Copy-Item -LiteralPath $larpExe -Destination (Join-Path $binDir 'larp.exe') -Force
Copy-Item -LiteralPath (Join-Path $tpl 'bindings.ini') -Destination (Join-Path $binDir 'bindings.ini') -Force

$outShaders = Join-Path $binDir 'shader-replace'
if (Test-Path -LiteralPath $outShaders) {
    Remove-Item -LiteralPath $outShaders -Recurse -Force
}
Copy-Item -LiteralPath $shaderReplace -Destination $outShaders -Recurse -Force

$stamp = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
$cpu = if ($NativeCpu) { 'native (build machine instruction set)' } else { 'portable' }
$buildNote = @("DelusionFix built locally from source on $stamp", "CPU code generation: $cpu")
$buildNote | Set-Content -LiteralPath (Join-Path $binDir 'BUILD.txt') -Encoding UTF8

if ($LegacyScripts) {
    foreach ($f in 'configure.cmd', 'series-s.cmd', 'series-x.cmd', 'options.ini') {
        $srcFile = Join-Path $tpl $f
        if (Test-Path -LiteralPath $srcFile) {
            Copy-Item -LiteralPath $srcFile -Destination (Join-Path $OutDir $f) -Force
        }
    }
    $tplBin = Join-Path $tpl 'bin'
    if (Test-Path -LiteralPath $tplBin) {
        Get-ChildItem -LiteralPath $tplBin -File | ForEach-Object {
            Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $binDir $_.Name) -Force
        }
    }
    if (-not $SkipGpuFixer) {
        $fixerExe = Join-Path $fixer 'target\release\larp-gpu-fixer.exe'
        if (Test-Path -LiteralPath $fixerExe) {
            Copy-Item -LiteralPath $fixerExe -Destination (Join-Path $OutDir 'LarpGpuFixer.exe') -Force
        }
    }
    $buildNote | Set-Content -LiteralPath (Join-Path $OutDir 'BUILD.txt') -Encoding UTF8
}

Write-Host ''
Write-Host "Staged build at: $OutDir"
Write-Host 'Package layout:'
Write-Host "  $(Join-Path $OutDir 'larp-launcher.exe')  (GUI + CLI launcher & built-in GPU fixer)"
Write-Host "  $(Join-Path $OutDir 'config\delusionfix.ini')"
Write-Host "  $(Join-Path $OutDir 'bin\')              (larp.exe, bindings.ini, shader-replace\, plus runtime/SDK folders)"
