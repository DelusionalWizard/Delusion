@echo off
setlocal
"%SystemRoot%\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /optimize+ /target:exe /platform:x64 /out:"%~dp0..\BuildEngine.exe" /r:System.IO.Compression.dll /r:System.IO.Compression.FileSystem.dll /r:System.Web.Extensions.dll "%~dp0BuildEngine.cs"
exit /b %errorlevel%
