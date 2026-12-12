@echo off
setlocal
set "LARP_NATIVE_HDR=1"
call "%~dp0alias-off-test.cmd"
exit /b %ERRORLEVEL%
