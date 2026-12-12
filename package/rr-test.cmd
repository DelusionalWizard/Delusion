@echo off
setlocal
set "LARP_RR=1"
set "LARP_NATIVE_HDR=0"
set "LARP_XESS_FG=0"
set "LARP_RR_GUIDE_PROBE="
set "LARP_RR_LINEAGE="
set "LARP_STAGE_CAPTURE="
echo Ray Reconstruction requested at DLSS Quality. The runtime falls back to DLSS SR if needed.
call "%~dp0alias-off-test.cmd"
exit /b %ERRORLEVEL%
