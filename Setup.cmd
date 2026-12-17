@echo off
setlocal
powershell.exe -NoLogo -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Setup.ps1"
set "result=%ERRORLEVEL%"
pause
exit /b %result%
