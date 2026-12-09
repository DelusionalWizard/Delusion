<#
  Double-click bench: bench.cmd (repo root) starts this. Asks which build and a run name, then
  starts tools\run-bench.ps1 with the usual settings and prints the run's report at its end.
  Extra run-bench options can follow bench.cmd, as: bench.cmd -CardTimes -FrameRate 1000
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$games = Split-Path $root -Parent
$exe = Join-Path $games 'game_scarlett_master.exe'
$builds = [ordered]@{
  '1' = @('baseline (original + frame log)', (Join-Path $games 'bench\src-baseline-framelog\target\release\larp.exe'))
  '2' = @('next (E4 + E7 diagnostics)', (Join-Path $games 'bench\target-next\release\larp.exe'))
  '3' = @('softrt (newest main)', (Join-Path $games 'bench\target-softrt\release\larp.exe'))
}
Write-Host 'Which build?'
foreach ($k in $builds.Keys) {
  $there = if (Test-Path $builds[$k][1]) { '' } else { '  (not built)' }
  Write-Host "  $k  $($builds[$k][0])$there"
}
$pick = Read-Host 'Number'
if (-not $builds.Contains($pick)) { Write-Host 'No such build.'; return }
$larp = $builds[$pick][1]
if (-not (Test-Path $larp)) { Write-Host "Not built: $larp"; return }
$label = Read-Host 'Run name (as next-warm-r1; must be new)'
if (-not $label) { Write-Host 'A run name is needed.'; return }
& (Join-Path $PSScriptRoot 'run-bench.ps1') -Larp $larp -Exe $exe -Label $label @args
