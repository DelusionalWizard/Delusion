# Run in a separate PowerShell process via reset-test.cmd so overrides end with the session.
param([switch]$RayGuide)
$ErrorActionPreference = 'Stop'
$logs = Join-Path (Split-Path -Parent $PSScriptRoot) 'logs'
$prefix = if ($RayGuide) { 'rr-guides-' } else { 'reset-' }
$run = Join-Path $logs ($prefix + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
New-Item -ItemType Directory -Path $run | Out-Null
foreach ($name in 'play.log', 'prepare.log', 'frames.csv') {
    $old = Join-Path $logs $name
    if (Test-Path -LiteralPath $old) { Copy-Item -LiteralPath $old -Destination (Join-Path $run ("previous-" + $name)) }
}
$env:LARP_STAGE_CAPTURE = $run
$env:LARP_UPSCALER = 'dlss'
$env:LARP_FRAME_GENERATION = '0'
if ($RayGuide) {
    $env:LARP_RR_GUIDE_PROBE = '1'
    $env:LARP_NATIVE_HDR = '0'
    $env:LARP_XESS_FG = '0'
    $env:LARP_ALIAS_SHARE = '0'
    $env:LARP_UPSCALER_SCALE = '0.6666666666666666'
    Remove-Item Env:LARP_SKIP_PIPELINES -ErrorAction SilentlyContinue
    Write-Host 'At the benchmark shoreline, press F7 once. Wait five seconds, then quit normally.'
} else {
    Remove-Item Env:LARP_UPSCALER_SCALE -ErrorAction SilentlyContinue
    Write-Host 'At the same view press F7 with the outline visible on Quality, switch to Ultra Quality, wait ten seconds and press F7 again, then return to Quality.'
}
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'launch.ps1') -SeriesS -Benchmark
$gameExit = $LASTEXITCODE
foreach ($name in 'play.log', 'prepare.log', 'frames.csv') {
    $file = Join-Path $logs $name
    if (Test-Path -LiteralPath $file) { Copy-Item -LiteralPath $file -Destination $run }
}
if (Get-ChildItem -LiteralPath $run -Filter '*.dds') {
    $python = Join-Path $env:USERPROFILE '.cache\codex-runtimes\codex-primary-runtime\dependencies\python\python.exe'
    if (Test-Path -LiteralPath $python) {
        & $python -B (Join-Path $PSScriptRoot 'preview_stages.py') $run
        if ($LASTEXITCODE) { Write-Warning 'Some PNG previews could not be decoded; the original DDS captures are available.' }
    }
}
Write-Host "Reset log and captures: $run"
exit $gameExit
