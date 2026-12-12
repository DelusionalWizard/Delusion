# Starts the game with the program in this folder, in its window, and waits for it to end. Started by
# series-x.cmd (the game sees an Xbox Series X) and series-s.cmd (which passes -SeriesS); both hand on
# -Intro, which keeps the game's intro video. The launcher (Delusion.exe) runs it the same way.
#
# The game's folder and the options are read from options.ini in the package's folder (options.ps1;
# configure.cmd writes the folder, the output size and the add-ons into it), at each launch. The
# shader cache, the game's saves and settings, and the log stay there too: cache\, data\,
# logs\play.log (written anew at each launch). Nothing is asked and nothing is downloaded here: DLSS's, Streamline's and FSR's
# libraries are configure.cmd's to fetch, and the game starts without those that are not there.
param([switch]$Intro, [switch]$SeriesS, [switch]$SkipPrepare, [switch]$Benchmark, [switch]$TvMinigameTest)
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
$here = Split-Path -Parent $bin
$warpBenchmark = $Benchmark -and $env:LARP_FRAME_WARP -eq '1'
$spillBenchmark = $Benchmark -and $env:LARP_WORLD_SPILL_TEST -eq '1'
if (($warpBenchmark -or $spillBenchmark -or $TvMinigameTest) -and (Get-Process -Name larp, game_scarlett_master -ErrorAction SilentlyContinue)) {
    throw 'Quit the current game before starting this benchmark.'
}
if ($TvMinigameTest) {
    $main = Join-Path (Split-Path -Parent $here) 'launcher-pkg'
    if (Test-Path -LiteralPath (Join-Path $main 'options.ini')) { $here = $main }
    $env:LARP_TV_MINIGAME_TEST = '1'
} elseif ($spillBenchmark -and $env:LARP_SPILL_STATE_ROOT) {
    $here = (Resolve-Path -LiteralPath $env:LARP_SPILL_STATE_ROOT).Path
} elseif ($warpBenchmark -and $env:LARP_FRAME_WARP_STATE_ROOT) {
    $here = (Resolve-Path -LiteralPath $env:LARP_FRAME_WARP_STATE_ROOT).Path
}

. (Join-Path $bin 'options.ps1')
. (Join-Path $bin 'libraries.ps1')
$ini = Join-Path $here 'options.ini'
$opt = Read-Options $ini

# The launcher can claim the pending ticket right until we commit to the game.
# Command-line launches have no ticket and behave as before.
$launchControl = $env:LARP_LAUNCH_CONTROL
function Test-LaunchCancelled {
    $launchControl -and (Test-Path -LiteralPath (Join-Path $launchControl 'cancelled') -PathType Leaf)
}
if (Test-LaunchCancelled) { exit 1223 }
if ($opt['hide_pipeline_banner'] -eq 'on' -and !$env:LARP_HIDE_PIPELINE_BANNER) {
    $env:LARP_HIDE_PIPELINE_BANNER = '1'
}
if ($opt['kept_texture_cache_mb'] -ne 'default' -and !$env:LARP_KEPT_CACHE_MB -and !$env:LARP_KEPT_MIPS_MB) {
    $env:LARP_KEPT_CACHE_MB = $opt['kept_texture_cache_mb']
}
if (!$Benchmark) {
    foreach ($setting in @{
        LARP_RR = 'ray_reconstruction'
        LARP_FRAME_WARP = 'frame_warp'
        LARP_ALIAS_SHARE = 'alias_sharing'
        LARP_WARM_MANIFEST = 'warm_pipeline_index'
        LARP_SMALL_TEXTURE_HEAPS = 'small_texture_heaps'
        LARP_CARD_GUARD = 'card_guard'
        LARP_LPT_DYNAMIC_POP = 'lpt_dynamic_pop'
        LARP_RT_PHASE_BOOST = 'rt_phase_boost'
    }.GetEnumerator()) {
        $value = switch ($opt[$setting.Value]) {
            'on' { '1' }
            'off' { '0' }
            'verify' { 'verify' }
        }
        if ($null -ne $value -and !(Test-Path "Env:$($setting.Key)")) {
            Set-Item "Env:$($setting.Key)" $value
        }
    }
    if ($opt['gantt_frame'] -ne 'off' -and !(Test-Path Env:LARP_GANTT_FRAME)) {
        $env:LARP_GANTT_FRAME = $opt['gantt_frame']
    }
    if ($opt['frame_generation_backend'] -ne 'game') {
        if (!$env:LARP_XESS_FG) {
            $env:LARP_XESS_FG = if ($opt['frame_generation_backend'] -eq 'xess') { '1' } else { '0' }
        }
        if (!$env:LARP_FRAME_GENERATION) { $env:LARP_FRAME_GENERATION = '0' }
    }
}
$owned = @(Get-OwnedAddons $opt['licenses'] $ini)

if (-not $opt['game_dir']) { throw "no game folder in ${ini}: run configure.cmd first" }
$title = Join-Path $opt['game_dir'] 'game_scarlett_master.exe'
if (-not (Test-Path -LiteralPath $title)) { throw "no game at ${title}: run configure.cmd again" }

# Reset launcher-managed switches while preserving user-specified LARP_* overrides (e.g. LARP_PIPELINE_WAIT_MS).
foreach ($managed in 'LARP_CACHE_DIR', 'LARP_DATA_DIR', 'LARP_FRAME_RATE', 'LARP_RESOLUTION', 'LARP_DLSS_PATH', 'LARP_FSR_PATH', 'LARP_OWNED', 'LARP_MNK_BINDINGS', 'LARP_CONTROLLER_BINDINGS', 'LARP_SOFT_RT', 'LARP_RT', 'LARP_VRAM_TRIM', 'LARP_MFG_UNLOCKER', 'LARP_MFG_UNLOCKER_DLL', 'LARP_WEATHER_FIX') {
    Remove-Item "env:$managed" -ErrorAction SilentlyContinue
}
$env:LARP_CACHE_DIR = Join-Path $here 'cache'
$env:LARP_DATA_DIR = Join-Path $here 'data'
$env:LARP_MODS_DIR = Join-Path $here 'mods'
$launcherIni = Join-Path $here 'launcher.ini'
if (Test-Path -LiteralPath $launcherIni -PathType Leaf) {
    foreach ($line in Get-Content -LiteralPath $launcherIni -Encoding UTF8) {
        if ($line -match '^\s*launcher_language\s*=\s*([a-z]{2}-[a-z]{2})\s*(?:[;#].*)?$') {
            $env:LARP_UI_LANGUAGE = $Matches[1]
        }
    }
}
if ($opt['game_language'] -and $opt['game_language'] -ne 'auto') { $env:LARP_GAME_LANGUAGE = $opt['game_language'] }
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
$controllerBindings = Join-Path $here 'controller-bindings.ini'
if (Test-Path -LiteralPath $controllerBindings -PathType Leaf) { $env:LARP_CONTROLLER_BINDINGS = $controllerBindings }

$logs = Join-Path $here 'logs'
$pagingBenchmark = $Benchmark -and $env:LARP_WORLD_RAM_RECLAIM -eq '1'
if ($TvMinigameTest) {
    $logs = Join-Path $logs ('tv-minigame-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    $env:LARP_FRAME_LOG = Join-Path $logs 'frames.csv'
} elseif ($pagingBenchmark) {
    $prefix = if ($spillBenchmark) { 'spill-' }
    elseif ($env:LARP_WORLD_RAM_OWNERS -eq '1') { 'ram-owners-' }
    else { 'paging-' }
    $logs = Join-Path $logs ($prefix + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
} elseif ($warpBenchmark) {
    $logs = Join-Path $logs ('frame-warp-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
}
New-Item -ItemType Directory -Force $env:LARP_CACHE_DIR, $env:LARP_DATA_DIR, $logs | Out-Null
if ($env:LARP_GANTT_FRAME -match '^[0-9]+$' -and !$env:LARP_GANTT_PATH) {
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
    $env:LARP_GANTT_PATH = Join-Path $logs "phases-$($env:LARP_GANTT_FRAME)-$stamp-$PID.csv"
}
$log = Join-Path $logs 'play.log'
# Every frame into logs\frames.csv (`frame_log = off` in options.ini skips it); the session's
# summary goes to play.log either way when it is on. A frame log asked for by name is kept.
if (($pagingBenchmark -or $warpBenchmark -or $opt['frame_log'] -ne 'off') -and -not $env:LARP_FRAME_LOG) { $env:LARP_FRAME_LOG = Join-Path $logs 'frames.csv' }
Set-Location $here
$args_ = @('run', "`"$title`"", '--execute')
if ($SeriesS) { $args_ += @('--console', 'series-s') }
# The game's streamed-memory budget: auto (sized to the card; `default` reads as auto), title
# (the console's own) or MB.
$args_ += @('--stream-budget', $(if ($opt['stream_budget'] -in 'default', 'auto') { 'auto' } else { $opt['stream_budget'] }))
$args_ += '--'
if (-not $Intro) { $args_ += '-skipToIIS' }
$fpsLabel = if ($opt['frame_rate'] -eq 'default') { 'frame-rate cap from the game settings (settings.ini)' } elseif ($opt['frame_rate'] -in '0', 'uncapped', 'unlimited') { 'uncapped (1000 FPS max)' } else { "$($opt['frame_rate']) frames a second (fixed here, wins over the game settings)" }
Write-Host "game: $title, as an Xbox Series $(if ($SeriesS) { 'S' } else { 'X' })"
$sizeLabel = if ($size -ne $opt['resolution']) { "$size (for $($opt['resolution']))" } else { $size }
Write-Host "options.ini: $fpsLabel, output size $sizeLabel, stream budget $($opt['stream_budget']), add-ons owned: $(if ($owned.Count) { $owned -join ', ' } else { 'none' })"
if ($absent.Count) { Write-Host "not in bin\: $($absent -join ', ') (the game runs without; configure.cmd downloads them)" }
Write-Host "ray tracing: $(if ($opt['ray_tracing'] -eq 'off') { 'off (ray_tracing = off)' } elseif ($opt['soft_rt'] -eq 'on') { 'software (soft_rt = on)' } else { 'hardware (soft_rt = off)' })"
if (!$Benchmark -and $opt['hdr'] -eq 'on' -and !$env:LARP_NATIVE_HDR) { $env:LARP_NATIVE_HDR = '1' }
if ($env:LARP_NATIVE_HDR -eq '1') { Write-Host 'Native HDR requested. Windows HDR must be enabled on the primary display.' }
Write-Host "log:  $log"
# Prepare shaders before play (`prepare = auto`): `larp precompile --if-needed` makes the pipelines
# earlier sessions listed, on every core, with the game's own environment (so its translations
# are the ones the game reads), and returns at once when nothing changed. The game's menu would
# make the same ones on its workers; here they are done first. Its output: logs\prepare.log.
if (!$SkipPrepare -and $opt['prepare'] -eq 'auto') {
    Write-Host 'preparing shaders (prepare = auto; off in options.ini skips it) ...'
    $prep = Join-Path $logs 'prepare.log'
    $q = Start-Process -FilePath (Join-Path $bin 'larp.exe') -ArgumentList 'precompile', '--if-needed' -NoNewWindow -PassThru `
        -RedirectStandardOutput $prep -RedirectStandardError "$prep.err"
    $null = $q.Handle
    if ($launchControl) {
        while (!$q.WaitForExit(100)) {
            if (Test-LaunchCancelled) {
                try { $q.Kill() } catch {
                    if (!$q.HasExited) { throw }
                }
                $q.WaitForExit()
                break
            }
        }
    } else {
        $q.WaitForExit()
    }
    Get-Content "$prep.err" | Add-Content $prep
    Remove-Item -LiteralPath "$prep.err"
    Get-Content $prep | Where-Object { $_ -like 'precompile:*' } | Select-Object -Last 1 | Write-Host
    if (Test-LaunchCancelled) { exit 1223 }
    if ($q.ExitCode -ne 0) { Write-Warning "preparing shaders failed (exit $($q.ExitCode)); the game makes them itself. See $prep" }
}
if ($launchControl) {
    try {
        $decision = Join-Path $launchControl 'decision'
        $ticket = [IO.File]::Open($decision, [IO.FileMode]::CreateNew)
        $ticket.Dispose()
    } catch [IO.IOException] {
        # Only the launcher can make this file before our attempt.
        if (Test-Path -LiteralPath $decision -PathType Leaf) { exit 1223 }
        throw
    }
    [IO.File]::Open((Join-Path $launchControl 'started'), [IO.FileMode]::CreateNew).Dispose()
}
$p = Start-Process -FilePath (Join-Path $bin 'larp.exe') -ArgumentList $args_ -NoNewWindow -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError "$log.err"
$null = $p.Handle
$p.WaitForExit()
Get-Content "$log.err" | Add-Content $log
Remove-Item -LiteralPath "$log.err"
Write-Host "exit $($p.ExitCode)"
exit $p.ExitCode
