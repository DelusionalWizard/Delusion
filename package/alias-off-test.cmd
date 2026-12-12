@echo off
setlocal
set "LARP_ALIAS_SHARE=0"
set "LARP_SKIP_PIPELINES="
echo DLSS Quality, frame generation off, alias sharing off for this run.
call "%~dp0quality-test.cmd"
exit /b %ERRORLEVEL%
