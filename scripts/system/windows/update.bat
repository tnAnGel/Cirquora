@echo off
rem Update the helper without a leak window. Wrapper for update.ps1; all arguments pass through (-DryRun prints only and needs no elevation).
rem Elevates via UAC when not administrator. Plain cmd.exe, no PowerShell profile, execution policy bypassed for THIS script only.
echo %* | findstr /i /c:"-DryRun" >nul
if %errorlevel% equ 0 goto run
net session >nul 2>&1
if %errorlevel% equ 0 goto run
echo Requesting administrator rights...
powershell.exe -NoProfile -Command "Start-Process -Verb RunAs -Wait -FilePath powershell.exe -ArgumentList '-NoProfile -ExecutionPolicy Bypass -File \"%~dp0update.ps1\" %*'"
exit /b %errorlevel%
:run
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0update.ps1" %*
exit /b %errorlevel%
