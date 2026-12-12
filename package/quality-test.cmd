@echo off
setlocal
set "LARP_UPSCALER=dlss"
set "LARP_UPSCALER_SCALE=0.6666666666666666"
set "LARP_FRAME_GENERATION=0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\launch.ps1" -SeriesS -Benchmark
exit /b %ERRORLEVEL%
