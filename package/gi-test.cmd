@echo off
setlocal
set "LARP_SKIP_PIPELINES="
echo The GI experiment is retired. Starting standard DLSS Quality.
call "%~dp0quality-test.cmd"
exit /b %ERRORLEVEL%
