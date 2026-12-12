@echo off
setlocal
set "LARP_FRAME_WARP=1"
set "LARP_REFLEX=on"
set "LARP_RR=0"
set "LARP_NATIVE_HDR=0"
set "LARP_XESS_FG=0"
set "LARP_WORLD_RAM_RECLAIM=0"
set "LARP_FRAME_LOG="
if exist "%~dp0..\launcher-pkg\options.ini" set "LARP_FRAME_WARP_STATE_ROOT=%~dp0..\launcher-pkg"
echo Reflex 2 Frame Warp requested, at DLSS Quality with frame generation off.
call "%~dp0alias-off-test.cmd"
exit /b %ERRORLEVEL%
