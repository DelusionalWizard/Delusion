@echo off
rem Double-click: pick a build and a run name; the run's report prints at its end.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\bench-menu.ps1" %*
pause
