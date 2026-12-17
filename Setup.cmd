@echo off
setlocal
"%~dp0BuildEngine.exe"
set "result=%ERRORLEVEL%"
pause
exit /b %result%
