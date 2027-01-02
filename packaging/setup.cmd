@echo off
rem Runs setup.ps1, which Windows would open in an editor on a double-click.
powershell -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0setup.ps1"
set code=%errorlevel%
echo.
pause
exit /b %code%
