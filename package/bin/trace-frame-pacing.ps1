# Capture display timing for the running package. Elevate only the ETW collector
# when the current token lacks graphics trace rights.
[CmdletBinding()]
param([ValidateRange(5, 300)][int]$Seconds = 30)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'larp.exe'
$game = @(Get-CimInstance Win32_Process -Filter "Name = 'larp.exe'" | Where-Object {
    $_.ExecutablePath -eq $exe -and $_.CommandLine -match '\srun\s'
})
if ($game.Count -ne 1) { throw 'Start one game from this package and load the scene before starting the trace.' }
$pm = Join-Path $env:ProgramFiles 'NVIDIA Corporation\FrameViewSDK\bin\PresentMon_x64.exe'
if (-not (Test-Path -LiteralPath $pm)) { $pm = (Get-Command PresentMon.exe -ErrorAction Stop).Source }
$logs = Join-Path (Split-Path -Parent $PSScriptRoot) 'logs'
$csv = Join-Path $logs ("fg-display-{0:yyyyMMdd-HHmmss-fff}.csv" -f (Get-Date))
$session = "CNF-FG-$PID"
$opts = @{
    FilePath = $pm
    ArgumentList = @('--process_id', $game[0].ProcessId, '--session_name', $session, '--track_frame_type',
        '--no_console_stats', '--timed', $Seconds, '--terminate_after_timed', '--terminate_on_proc_exit',
        '--output_file', ('"' + $csv + '"'))
    WindowStyle = 'Hidden'
    PassThru = $true
}
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
$perfLogUsers = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-559')
if (-not ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or $principal.IsInRole($perfLogUsers))) {
    $opts.Verb = 'RunAs'
    Write-Host "Windows requires permission for the display-timing collector. The game keeps its current permissions."
}
Write-Host "Return to the game. Recording display events for $Seconds seconds."
$trace = Start-Process @opts
$trace.WaitForExit()
if ($trace.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $csv) -or -not (Get-Content -LiteralPath $csv -TotalCount 2 | Select-Object -Skip 1)) {
    throw "No usable display trace (collector exit $($trace.ExitCode)). Application timings are in play.log."
}
Write-Host "Display timing saved in $csv"
