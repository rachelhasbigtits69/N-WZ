@echo off
rem Runs rmlx.exe and starts it again while it exits with 3 (/restart). Any other code is passed on, so a crash is
rem never retried in a loop; when double-clicked, the window waits so the error can be read.
cd /d "%~dp0" || exit /b 1
:again
"%~dp0rmlx.exe" %*
set code=%errorlevel%
if %code%==3 (
    ping -n 2 127.0.0.1 >nul
    goto again
)
if not %code%==0 echo %cmdcmdline% | find /i "%~nx0" >nul && pause
exit /b %code%
