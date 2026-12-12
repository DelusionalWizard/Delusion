@echo off
setlocal
set "LARP_WORLD_RAM_OWNERS=1"
echo World-entry RAM ownership test. This run writes a separate ram-owners log folder.
call "%~dp0paging-test.cmd"
exit /b %ERRORLEVEL%
