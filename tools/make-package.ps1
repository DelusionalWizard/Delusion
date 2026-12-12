# Lays out the player's package (the DelusionFix layout the launcher expects) from a build:
#
#   <Out>\Delusion.exe                 the launcher (launcher\, built into ..\bench\target-launcher)
#   <Out>\series-x.cmd, series-s.cmd   start without the launcher (bin\launch.ps1)
#   <Out>\configure.cmd                setup without the launcher (bin\configure.ps1)
#   <Out>\options.ini, bindings.ini    from package\, only where the folder has none yet
#   <Out>\bin\larp.exe, shader-replace\, *.ps1, and the runtime libraries the build folder has
#   <Out>\BUILD.txt                    the version and commit
#
# Run again to update a folder in place: the player's options.ini, bindings.ini, cache\, data\ and
# logs\ are left alone. The AI doesn't run the game; this only copies files.
#
#   powershell -File tools\make-package.ps1                      -> ..\bench\package
#   powershell -File tools\make-package.ps1 -Out D:\Delusion
param(
    [string]$Out = (Join-Path $PSScriptRoot '..\..\bench\package'),
    [string]$Build = (Join-Path $PSScriptRoot '..\..\bench\target-softrt'),
    [string]$Launcher = (Join-Path $PSScriptRoot '..\..\bench\target-launcher\release\delusion-launcher.exe'),
    [switch]$WithoutRuntimes
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$template = Join-Path $repo 'package'
$release = Join-Path $Build 'release'
$larp = Join-Path $release 'larp.exe'
foreach ($need in $larp, $Launcher) {
    if (-not (Test-Path -LiteralPath $need -PathType Leaf)) { throw "not built: $need" }
}
# build.rs writes the replacement shaders into the repo's target\ (the newest); the bench keeps a copy
# beside the build.
$replace = @((Join-Path $repo 'target\shader-replace'), (Join-Path $Build 'shader-replace')) |
    Where-Object { Test-Path -LiteralPath $_ -PathType Container } | Select-Object -First 1
if (-not $replace) { throw "no shader-replace folder in $Build or the repo's target\" }

$bin = Join-Path $Out 'bin'
New-Item -ItemType Directory -Force $Out, $bin | Out-Null
$binItem = Get-Item -LiteralPath $bin -Force
if ($binItem.LinkType) { throw "$bin is a link ($($binItem.LinkType)); remove it (rmdir) and run again" }

# The scripts and starters: always the template's. The player's own files: only when missing.
Copy-Item -Force (Join-Path $template 'bin\*.ps1') $bin
Copy-Item -Force (Join-Path $PSScriptRoot 'preview_stages.py') $bin
foreach ($f in 'series-x.cmd', 'series-s.cmd', 'configure.cmd', 'quality-test.cmd', 'reset-test.cmd', 'gi-test.cmd', 'alias-off-test.cmd', 'hdr-test.cmd', 'xess-fg-test.cmd', 'rr-guide-test.cmd', 'rr-lineage-test.cmd', 'rr-test.cmd', 'paging-test.cmd', 'ram-owners-test.cmd', 'frame-warp-test.cmd', 'spill-test.cmd', 'tv-minigame-test.cmd') { Copy-Item -Force (Join-Path $template $f) $Out }
foreach ($f in 'options.ini', 'bindings.ini') {
    if (-not (Test-Path -LiteralPath (Join-Path $Out $f))) { Copy-Item (Join-Path $template $f) $Out }
}

Copy-Item -Force $Launcher (Join-Path $Out 'Delusion.exe')
Copy-Item -Force $larp $bin
$sr = Join-Path $bin 'shader-replace'
if (Test-Path -LiteralPath $sr) { Remove-Item -Recurse -Force -LiteralPath $sr }
New-Item -ItemType Directory -Path $sr | Out-Null
# The tracked source list is authoritative. A previous build can leave
# retired compiled files in the target directory.
Get-ChildItem -LiteralPath (Join-Path $repo 'shaders\replace') -File | ForEach-Object {
    $source = $_
    $name = switch ($source.Extension) {
        '.hlsl' { $source.BaseName + '.dxil' }
        '.views' { $source.Name }
        '.interface' { $source.Name }
    }
    if ($name) { Copy-Item -LiteralPath (Join-Path $replace $name) -Destination $sr }
}

# Runtime libraries the build folder holds (the launcher's Setup downloads any that are missing).
foreach ($lib in 'SDL3.dll', 'D3D12', 'dlss', 'streamline', 'fsr', 'xess') {
    $from = Join-Path $release $lib
    if (!$WithoutRuntimes -and (Test-Path -LiteralPath $from)) { Copy-Item -Recurse -Force $from $bin }
}

$version = (Get-Content -LiteralPath (Join-Path $repo 'VERSION') -TotalCount 1).Trim()
$commit = (& git -C $repo rev-parse --short HEAD 2>$null)
$dirty = @(& git -C $repo status --porcelain 2>$null).Count
"Delusion $version`r`ncommit $commit$(if ($dirty) { " + $dirty uncommitted" })`r`nbuilt $(Get-Date -Format 'yyyy-MM-dd HH:mm')`r`n" |
    Set-Content -LiteralPath (Join-Path $Out 'BUILD.txt') -Encoding ASCII
Write-Host "package: $((Resolve-Path -LiteralPath $Out).Path) (Delusion $version, $commit)"
