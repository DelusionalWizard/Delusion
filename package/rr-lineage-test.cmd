@echo off
setlocal
set "LARP_RR_GUIDE_PROBE=1"
set "LARP_RR_LINEAGE=1"
set "LARP_NATIVE_HDR=0"
set "LARP_XESS_FG=0"
set "LARP_STAGE_CAPTURE="
echo RR guide lineage is logged automatically. No capture key is needed.
call "%~dp0alias-off-test.cmd"
exit /b %ERRORLEVEL%
