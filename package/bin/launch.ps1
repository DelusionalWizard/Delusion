# Starts the game with the program in this folder, in its window, and waits for it to end. Started by
# series-x.cmd (the game sees an Xbox Series X) and series-s.cmd (which passes -SeriesS); both hand on
# -Intro, which keeps the game's intro video. The launcher (Delusion.exe) runs it the same way.
#
# The game's folder and the options are read from options.ini in the package's folder (options.ps1;
# configure.cmd writes the folder, the output size and the add-ons into it), at each launch. The
# shader cache, the game's saves and settings, and the log stay there too: cache\, data\,
# logs\play.log (written anew at each launch). Nothing is asked and nothing is downloaded here: DLSS's, Streamline's and FSR's
# libraries are configure.cmd's to fetch, and the game starts without those that are not there.
param([switch]$Intro, [switch]$SeriesS)
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
$here = Split-Path -Parent $bin

. (Join-Path $bin 'options.ps1')
. (Join-Path $bin 'libraries.ps1')
$ini = Join-Path $here 'options.ini'
$opt = Read-Options $ini
$owned = @(Get-OwnedAddons $opt['licenses'] $ini)

if (-not $opt['game_dir']) { throw "no game folder in ${ini}: run configure.cmd first" }
$title = Join-Path $opt['game_dir'] 'game_scarlett_master.exe'
if (-not (Test-Path -LiteralPath $title)) { throw "no game at ${title}: run configure.cmd again" }

# Reset launcher-managed switches while preserving user-specified LARP_* overrides (e.g. LARP_PIPELINE_WAIT_MS).
foreach ($managed in 'LARP_CACHE_DIR', 'LARP_DATA_DIR', 'LARP_FRAME_RATE', 'LARP_RESOLUTION', 'LARP_DLSS_PATH', 'LARP_FSR_PATH', 'LARP_OWNED', 'LARP_MNK_BINDINGS', 'LARP_SOFT_RT', 'LARP_RT', 'LARP_VRAM_TRIM', 'LARP_MFG_UNLOCKER', 'LARP_MFG_UNLOCKER_DLL', 'LARP_WEATHER_FIX') {
    Remove-Item "env:$managed" -ErrorAction SilentlyContinue
}
$env:LARP_CACHE_DIR = Join-Path $here 'cache'
$env:LARP_DATA_DIR = Join-Path $here 'data'
# The frame-rate cap: the game's settings file (the launcher and the F10 menu set it) unless
# options.ini names one, which then wins over both.
if ($opt['frame_rate'] -ne 'default') { $env:LARP_FRAME_RATE = Resolve-FrameRate $opt['frame_rate'] }
# MFG Unlocker (a winmm.dll the launcher copied into bin\mfg), loaded before the device.
if ($opt['mfg_unlocker'] -eq 'on') { $env:LARP_MFG_UNLOCKER = '1' }
if ($opt['weather_fix'] -eq 'off') { $env:LARP_WEATHER_FIX = '0' }
# The output size the game renders at; without the variable the game keeps the one its settings hold.
# A size the game has no mode for (ultrawide, 16:10) runs at the largest of its own that fits.
$size = Resolve-Resolution $opt['resolution']
if ($size -ne 'default') { $env:LARP_RESOLUTION = $size }
# Software ray tracing: the title's ray traces in shader code, not on the card's ray-tracing units.
if ($opt['ray_tracing'] -eq 'off') { $env:LARP_RT = 'off' }
elseif ($opt['soft_rt'] -eq 'on') { $env:LARP_SOFT_RT = '1' }
# DLSS's and FSR's libraries, where configure.cmd put them. Streamline's folder is bin\streamline,
# where the program looks for it by itself.
$env:LARP_DLSS_PATH = Join-Path $bin 'dlss'
$env:LARP_FSR_PATH = Join-Path $bin 'fsr'
$absent = @(Get-LibrarySets | Where-Object { @(Get-MissingFiles $bin $_).Count } | ForEach-Object { $_.name })
$runtime = @(Get-RuntimeLibrarySets | ForEach-Object { Get-MissingFiles $bin $_ })
if ($runtime.Count) { Write-Warning "Runtime files missing: $($runtime -join ', '). Run configure.cmd to install them." }
if ($owned.Count) { $env:LARP_OWNED = ($owned | ForEach-Object { $Addons[$_].id }) -join ',' }
# The bundled binding file is a fallback; an existing controls.ini still takes precedence.
$bindings = Join-Path $here 'bindings.ini'
if (Test-Path $bindings) { $env:LARP_MNK_BINDINGS = $bindings }

$logs = Join-Path $here 'logs'
New-Item -ItemType Directory -Force $env:LARP_CACHE_DIR, $env:LARP_DATA_DIR, $logs | Out-Null
$log = Join-Path $logs 'play.log'
Set-Location $here
$args_ = @('run', "`"$title`"", '--execute')
if ($SeriesS) { $args_ += @('--console', 'series-s') }
if ($opt['stream_budget'] -ne 'default') { $args_ += @('--stream-budget', $opt['stream_budget']) }
$args_ += '--'
if (-not $Intro) { $args_ += '-skipToIIS' }
$fpsLabel = if ($opt['frame_rate'] -eq 'default') { 'frame-rate cap from the game settings (settings.ini)' } elseif ($opt['frame_rate'] -in '0', 'uncapped', 'unlimited') { 'uncapped (1000 FPS max)' } else { "$($opt['frame_rate']) frames a second (fixed here, wins over the game settings)" }
Write-Host "game: $title, as an Xbox Series $(if ($SeriesS) { 'S' } else { 'X' })"
$sizeLabel = if ($size -ne $opt['resolution']) { "$size (for $($opt['resolution']))" } else { $size }
Write-Host "options.ini: $fpsLabel, output size $sizeLabel, stream budget $($opt['stream_budget']), add-ons owned: $(if ($owned.Count) { $owned -join ', ' } else { 'none' })"
if ($absent.Count) { Write-Host "not in bin\: $($absent -join ', ') (the game runs without; configure.cmd downloads them)" }
Write-Host "ray tracing: $(if ($opt['ray_tracing'] -eq 'off') { 'off (ray_tracing = off)' } elseif ($opt['soft_rt'] -eq 'on') { 'software (soft_rt = on)' } else { 'hardware (soft_rt = off)' })"
if ($opt['hdr'] -eq 'on') { Write-Host 'hdr = on: this build has no HDR output yet; the game runs in SDR' }
Write-Host "log:  $log"
# Prepare shaders before play (`prepare = auto`): `larp precompile --if-needed` makes the pipelines
# earlier sessions listed, on every core, with the game's own environment (so its translations
# are the ones the game reads), and returns at once when nothing changed. The game's menu would
# make the same ones on its workers; here they are done first. Its output: logs\prepare.log.
if ($opt['prepare'] -eq 'auto') {
    Write-Host 'preparing shaders (prepare = auto; off in options.ini skips it) ...'
    $prep = Join-Path $logs 'prepare.log'
    $q = Start-Process -FilePath (Join-Path $bin 'larp.exe') -ArgumentList 'precompile', '--if-needed' -NoNewWindow -PassThru `
        -RedirectStandardOutput $prep -RedirectStandardError "$prep.err"
    $null = $q.Handle
    $q.WaitForExit()
    Get-Content "$prep.err" | Add-Content $prep
    Remove-Item -LiteralPath "$prep.err"
    Get-Content $prep | Where-Object { $_ -like 'precompile:*' } | Select-Object -Last 1 | Write-Host
    if ($q.ExitCode -ne 0) { Write-Warning "preparing shaders failed (exit $($q.ExitCode)); the game makes them itself. See $prep" }
}
$p = Start-Process -FilePath (Join-Path $bin 'larp.exe') -ArgumentList $args_ -NoNewWindow -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError "$log.err"
$null = $p.Handle
$p.WaitForExit()
Get-Content "$log.err" | Add-Content $log
Remove-Item -LiteralPath "$log.err"
Write-Host "exit $($p.ExitCode)"
exit $p.ExitCode
