@echo off
setlocal
set "LARP_WORLD_RAM_RECLAIM=1"
set "LARP_FRAME_WARP=0"
set "LARP_RR=0"
set "LARP_NATIVE_HDR=0"
set "LARP_XESS_FG=0"
set "LARP_RR_GUIDE_PROBE="
set "LARP_RR_LINEAGE="
set "LARP_STAGE_CAPTURE="
set "LARP_FRAME_LOG="
if not "%LARP_WORLD_RAM_OWNERS%"=="1" if not "%LARP_WORLD_SPILL_TEST%"=="1" echo World-entry RAM recovery test. This run writes a separate paging log folder.
call "%~dp0alias-off-test.cmd"
exit /b %ERRORLEVEL%
