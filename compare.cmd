@echo off
rem Double-click: compare bench runs by name, like for like (same in-world length).
set /p RUNS=Run names, separated by spaces:
python -I "%~dp0tools\runreport.py" %RUNS%
pause
