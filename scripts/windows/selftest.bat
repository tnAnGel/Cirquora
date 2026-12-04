@echo off
rem Smoke test for scripts\build.bat: parses arguments and prints plans, builds nothing, needs no toolchain.
rem Usage: scripts\windows\selftest.bat [path-to-build.bat]      exit code 0 = all checks passed
setlocal EnableExtensions DisableDelayedExpansion
set "BUILD=%~dp0..\build.bat"
if not "%~1"=="" set "BUILD=%~f1"
set "OUTF=%TEMP%\cirquora-selftest-%RANDOM%.txt"
set "FAILS=0"
set "CI=1"

call :expect 0 "selftest ok"        --selftest
call :expect 0 "selftest ok"        --selftest windows-x86_64 --component daemon,cli
call :expect 0 "daemon cli"         --selftest windows-x86_64 --component daemon,cli
call :expect 0 "selftest ok"        --selftest all --yes
call :expect 0 "selftest ok"        --selftest --os linux,windows --arch x86_64,arm64 --out "%TEMP%\cirquora out"
call :expect 0 "selftest ok"        --selftest check
call :expect 0 "windows-x86_64"     --list
call :expect 0 "USAGE"              --help
call :expect 0 "build.bat"          --version
call :expect 2 "unknown option"     --bogus
call :expect 2 "unknown platform"   plan9
call :expect 2 "unknown component"  --selftest --component nope
call :expect 2 "needs a value"      --out

del /q "%OUTF%" >nul 2>&1
if not "%FAILS%"=="0" (echo selftest: %FAILS% check^(s^) FAILED & exit /b 1)
echo selftest: all checks passed
exit /b 0

:expect
rem %1 = expected exit code, %2 = text that must appear in the output, rest = arguments for build.bat (cmd splits at commas; at most 9 pieces)
set "WANT=%~1"
set "TEXT=%~2"
shift
shift
call "%BUILD%" %1 %2 %3 %4 %5 %6 %7 %8 %9 >"%OUTF%" 2>&1
set "GOT=%ERRORLEVEL%"
set "OK=1"
if not "%GOT%"=="%WANT%" set "OK=0"
findstr /c:"%TEXT%" "%OUTF%" >nul 2>&1
if errorlevel 1 set "OK=0"
if "%OK%"=="1" (echo   ok    exit %GOT%  %TEXT%) else (
  echo   FAIL  exit %GOT% ^(want %WANT%^), expected text: %TEXT%
  type "%OUTF%"
  set /a FAILS+=1
)
exit /b 0
