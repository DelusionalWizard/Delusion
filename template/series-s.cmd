@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\update.ps1"
if errorlevel 1 (
    echo Update failed. Aborting launch.
    pause
    exit /b 1
)
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\launch.ps1" -SeriesS %*
pause