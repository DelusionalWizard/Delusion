@echo off
setlocal
set "LARP_WORLD_SPILL_TEST=1"
set "LARP_WORLD_RAM_OWNERS=0"
set "LARP_SMALL_TEXTURE_HEAPS=1"
if exist "%~dp0..\launcher-pkg\options.ini" set "LARP_SPILL_STATE_ROOT=%~dp0..\launcher-pkg"
echo Shared GPU memory test with smaller placement heaps. Logs go in a new spill folder.
call "%~dp0paging-test.cmd"
exit /b %ERRORLEVEL%
