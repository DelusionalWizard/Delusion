<#
.SYNOPSIS
  One benchmark run of larp with every setting pinned and recorded, a per-frame log
  (LARP_FRAME_LOG, new build only) and the layer's log. Everything is written outside the
  source tree. Each run restores the same save from a snapshot and uses the bench's own cache
  folder, so your normal cache and saves are left alone.

.EXAMPLE
  # Once: make the save snapshot every run starts from
  Copy-Item -Recurse C:\Games\DelusionFix-phase3\data "$env:LOCALAPPDATA\larp\bench-save"

.EXAMPLE
  # 8 GB laptop: Series S profile, 1080p, DLSS Quality, 30 FPS cap (the defaults)
  .\tools\run-bench.ps1 -Exe D:\Games\YourGame\game_scarlett_master.exe -Label new-r1

.EXAMPLE
  # The unmodified build, same settings and cache
  .\tools\run-bench.ps1 -Larp ..\bench\bin-baseline\larp.exe -Exe ... -Label base-r1

.EXAMPLE
  # Uncapped headroom run (the cap also sets the game clock's step: check that the
  # simulation speed looks right)
  .\tools\run-bench.ps1 -Exe ... -Label new-uncapped-r1 -FrameRate 1000

.NOTES
  Frame generation is forced off. After the run:
    python -I tools\benchstats.py <OutDir>\<Label>\frames.csv --skip-s 10
#>
param(
  [Parameter(Mandatory)] [string] $Exe,
  [Parameter(Mandatory)] [string] $Label,
  [string] $Larp = (Join-Path $PSScriptRoot '..\target\release\larp.exe'),
  [ValidateSet('series-s', 'series-x')] [string] $Console = 'series-s',
  [ValidateSet('3840x2160', '2560x1440', '1920x1080', '1664x936', '1280x720')] [string] $Resolution = '1920x1080',
  [ValidateSet('off', 'dlss', 'fsr')] [string] $Upscaler = 'dlss',
  [ValidateSet('quality', 'balanced', 'performance', 'ultra performance')] [string] $UpscalerScale = 'quality',
  [ValidateRange(1, 1000)] [int] $FrameRate = 30,
  [ValidateSet('full', '1 level down', '2 levels down')] [string] $TextureDetail = 'full',
  [ValidateSet('fast', 'title', 'free')] [string] $Cores = 'fast',
  # spare: pipeline workers leave the game's cores once its world starts (new build only); all: they don't
  [ValidateSet('spare', 'all')] [string] $PipelineCores = 'spare',
  [int] $CardBudgetMB = 0,
  [int] $StreamBudgetMB = 0,
  [string] $InputScript = '',
  [switch] $CardTimes,
  [switch] $PerfOverlay,
  [switch] $SoftRT,   # software ray tracing (LARP_SOFT_RT=1), for cards without DXR 1.1
  # VRAM trimming on (LARP_VRAM_TRIM=1); off otherwise, whatever the settings file says
  [switch] $VramTrim,
  [switch] $FrameRateAuto,
  # Empties the bench cache first (moved aside, not deleted)
  [switch] $ColdCache,
  # Keep the game's intro video (otherwise -skipToIIS is passed to the game)
  [switch] $Intro,
  # Every step but starting the game: checks paths, writes run.json, then removes the run folder
  [switch] $DryRun,
  [string] $CacheDir = (Join-Path $env:LOCALAPPDATA 'larp\bench-cache'),
  [string] $SaveFrom = (Join-Path $env:LOCALAPPDATA 'larp\bench-save'),
  [string] $OutDir = (Join-Path $env:LOCALAPPDATA 'larp\bench')
)
$ErrorActionPreference = 'Stop'
$run = Join-Path $OutDir $Label
if (Test-Path (Join-Path $run 'run.json')) { throw "$run already holds a run: pick another -Label" }
New-Item -ItemType Directory -Force $run | Out-Null
$larpExe = (Resolve-Path $Larp).Path
$bin = Split-Path $larpExe
foreach ($need in 'D3D12\D3D12Core.dll', 'dlss\nvngx_dlss.dll', 'streamline\sl.interposer.dll') {
  if (-not (Test-Path (Join-Path $bin $need))) { Write-Warning "$bin has no $need" }
}
# The replacement shaders: a distribution keeps them beside larp.exe, a cargo build in
# target\shader-replace (one up from target\release), which larp.exe does not look in by itself.
$replace = @((Join-Path $bin 'shader-replace'), (Join-Path (Split-Path $bin) 'shader-replace')) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $replace) { throw "no shader-replace folder beside $larpExe or one folder up: build it with cargo build --release -p larp" }
if (-not (Test-Path $SaveFrom)) { throw "no save snapshot at ${SaveFrom}: see the first example (Get-Help $PSCommandPath -Examples)" }

if ($ColdCache -and -not $DryRun -and (Test-Path $CacheDir)) {
  $aside = "$CacheDir.aside-$(Get-Date -Format yyyyMMdd-HHmmss)"
  Move-Item $CacheDir $aside
  "cold cache: $CacheDir moved to $aside" | Tee-Object (Join-Path $run 'cache.txt')
}
New-Item -ItemType Directory -Force $CacheDir | Out-Null
# The same save at every run's start.
$data = Join-Path $run 'data'
Copy-Item -Recurse $SaveFrom $data

# What the run is: recorded before it starts.
$gpu = (& nvidia-smi --query-gpu=name,driver_version,memory.total,power.limit --format=csv,noheader 2>$null) -join '; '
$scheme = (& powercfg /getactivescheme) -join ' '
$battery = Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue | Select-Object -First 1
$onAc = if ($battery) { $battery.BatteryStatus -eq 2 } else { $true }
$commit = (& git -C (Join-Path $PSScriptRoot '..') rev-parse --short HEAD 2>$null)
$dirty = (& git -C (Join-Path $PSScriptRoot '..') status --porcelain 2>$null | Measure-Object).Count
$info = [ordered]@{
  label = $Label; started = (Get-Date -Format o); commit = "$commit$(if ($dirty) { "+$dirty-uncommitted" })"
  larp = $larpExe; larp_sha256 = (Get-FileHash $larpExe).Hash; gpu = $gpu; power_scheme = $scheme; on_ac = $onAc
  cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name
  ram_gb = [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 1)
  console = $Console; resolution = $Resolution; upscaler = $Upscaler; upscaler_scale = $UpscalerScale
  frame_rate = $FrameRate; frame_generation = 'off'; texture_detail = $TextureDetail; cores = $Cores
  pipeline_cores = $PipelineCores; card_budget_mb = $CardBudgetMB; stream_budget_mb = $StreamBudgetMB
  input_script = $InputScript; card_times = [bool]$CardTimes; soft_rt = [bool]$SoftRT; vram_trim = [bool]$VramTrim; frame_rate_auto = [bool]$FrameRateAuto; cold_cache = [bool]$ColdCache
  cache_dir = $CacheDir; save_from = $SaveFrom; shader_replace = $replace
}
$info | ConvertTo-Json | Set-Content (Join-Path $run 'run.json')
if (-not $onAc) { Write-Warning 'On battery: plug the laptop in for benchmarks.' }

$env:LARP_CACHE_DIR = $CacheDir
$env:LARP_SHADER_REPLACE = $replace
$env:LARP_DATA_DIR = $data
$env:LARP_DLSS_PATH = Join-Path $bin 'dlss'
$env:LARP_FSR_PATH = Join-Path $bin 'fsr'
$env:LARP_FRAME_LOG = Join-Path $run 'frames.csv'
$env:LARP_RESOLUTION = $Resolution
$env:LARP_UPSCALER = $Upscaler
$env:LARP_UPSCALER_SCALE = @{ 'quality' = '0.667'; 'balanced' = '0.58'; 'performance' = '0.5'; 'ultra performance' = '0.334' }[$UpscalerScale]
$env:LARP_FRAME_RATE = "$FrameRate"
# The automatic cap off unless asked: a run measures the cap it names.
$env:LARP_FRAME_RATE_AUTO = if ($FrameRateAuto) { 'on' } else { 'off' }
$env:LARP_FRAME_GENERATION = 'off'
$env:LARP_TEXTURE_DETAIL = $TextureDetail
$env:LARP_CORES = $Cores
$env:LARP_PIPELINE_CORES = if ($PipelineCores -eq 'all') { 'all' } else { '' }
$env:LARP_CARD_TIMES = if ($CardTimes) { '1' } else { '' }
$env:LARP_PERF_OVERLAY = if ($PerfOverlay) { '1' } else { '' }
$env:LARP_SOFT_RT = if ($SoftRT) { '1' } else { '' }
$env:LARP_VRAM_TRIM = if ($VramTrim) { '1' } else { '0' }
$env:LARP_MFG_UNLOCKER = ''
$env:LARP_INPUT_SCRIPT = $InputScript

$larpArgs = @('run', "`"$Exe`"", '--execute', '--console', $Console)
if ($CardBudgetMB -gt 0) { $larpArgs += @('--card-budget', $CardBudgetMB) }
if ($StreamBudgetMB -gt 0) { $larpArgs += @('--stream-budget', $StreamBudgetMB) }
if (-not $Intro) { $larpArgs += @('--', '-skipToIIS') }

Write-Host "run $Label -> $run"
if ($DryRun) {
  Write-Host "dry run: would start $larpExe $($larpArgs -join ' ')"
  Write-Host "  in $bin; shaders $replace; cache $CacheDir; save copied to $data"
  Remove-Item -Recurse -Force $run
  return
}
$p = Start-Process -FilePath $larpExe -ArgumentList $larpArgs -WorkingDirectory $bin `
  -RedirectStandardOutput (Join-Path $run 'larp.out.log') -RedirectStandardError (Join-Path $run 'larp.log') -PassThru -Wait
"exit code $($p.ExitCode), ended $(Get-Date -Format o)" | Set-Content (Join-Path $run 'ended.txt')
Write-Host "done (exit $($p.ExitCode)). Frame log: $($env:LARP_FRAME_LOG)"
# The run's report: world start, in-world numbers, a warning for a short run, and why it ended
# badly if it did (tools/runreport.py). Kept beside the run as report.txt.
$report = Join-Path $PSScriptRoot 'runreport.py'
$py = Get-Command python -ErrorAction SilentlyContinue
if ($py -and (Test-Path $report)) {
  & $py.Source -I $report $run | Tee-Object -FilePath (Join-Path $run 'report.txt')
} else {
  Write-Host "(no python on PATH: run tools\runreport.py $Label by hand for the numbers)"
}
