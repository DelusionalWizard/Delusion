@echo off
setlocal
echo Cal's TV minigame test. Select New Game when you reach the console.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\launch.ps1" -SeriesS -TvMinigameTest
exit /b %ERRORLEVEL%
