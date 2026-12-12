@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\test-render-reset.ps1" -RayGuide
exit /b %ERRORLEVEL%
