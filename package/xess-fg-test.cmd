@echo off
setlocal
set "LARP_NATIVE_HDR=0"
set "LARP_XESS_FG=1"
set "LARP_ALIAS_SHARE=0"
set "LARP_SKIP_PIPELINES="
echo XeSS FG 2x comparison using the clean DLSS Quality SDR baseline.
call "%~dp0quality-test.cmd"
exit /b %ERRORLEVEL%
