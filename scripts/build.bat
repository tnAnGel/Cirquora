@echo off
rem ===========================================================================
rem Cirquora build script for Windows (cmd.exe). Same CLI as scripts/build.sh.
rem
rem   scripts\build.bat                       menu (interactive) / host platform
rem   scripts\build.bat all                   every platform (skips what this host cannot build)
rem   scripts\build.bat windows-arm64 linux   OS groups and/or <os>-<arch>
rem   scripts\build.bat windows-x86_64 --component daemon,cli
rem   scripts\build.bat --help
rem
rem No PowerShell is used. Raw tool output goes to <out>\logs\<step>.log.
rem STATUS: written without access to a Windows host; see docs/building.md.
rem         Run "scripts\build.bat --selftest" first (no build, parses and prints the plan).
rem ===========================================================================
setlocal EnableExtensions DisableDelayedExpansion
set "SELF=%~f0"
if /i "%~1"=="--_step" goto :internal_entry
set "_chk=%SELF%"
if not "%_chk:!=%"=="%_chk%" (
  echo error: the path of this script contains a "!" character; move the repository.
  exit /b 2
)
setlocal EnableDelayedExpansion

set "SCRIPT_VERSION=2"
set "ORIG=%CD%"
pushd "%~dp0.." || (echo error: cannot enter the repository root & exit /b 2)
set "ROOT=!CD!"
popd
set "UI_DIR=!ROOT!\apps\desktop\ui"
set "TAURI_DIR=!ROOT!\apps\desktop\src-tauri"

rem ---- matrix data (index 0..6)
set "NCB=7"
set "CB_NAME_0=linux-x86_64"   & set "CB_OS_0=linux"   & set "CB_ARCH_0=x86_64"    & set "CB_TRIPLE_0=x86_64-unknown-linux-gnu"
set "CB_NAME_1=linux-arm64"    & set "CB_OS_1=linux"   & set "CB_ARCH_1=arm64"     & set "CB_TRIPLE_1=aarch64-unknown-linux-gnu"
set "CB_NAME_2=windows-x86_64" & set "CB_OS_2=windows" & set "CB_ARCH_2=x86_64"    & set "CB_TRIPLE_2=x86_64-pc-windows-msvc"
set "CB_NAME_3=windows-arm64"  & set "CB_OS_3=windows" & set "CB_ARCH_3=arm64"     & set "CB_TRIPLE_3=aarch64-pc-windows-msvc"
set "CB_NAME_4=macos-x86_64"   & set "CB_OS_4=macos"   & set "CB_ARCH_4=x86_64"    & set "CB_TRIPLE_4=x86_64-apple-darwin"
set "CB_NAME_5=macos-arm64"    & set "CB_OS_5=macos"   & set "CB_ARCH_5=arm64"     & set "CB_TRIPLE_5=aarch64-apple-darwin"
set "CB_NAME_6=macos-universal" & set "CB_OS_6=macos"  & set "CB_ARCH_6=universal" & set "CB_TRIPLE_6=universal-apple-darwin"
for /l %%i in (0,1,6) do (
  set "SEL_%%i=0" & set "EXPL_%%i=0" & set "MODE_%%i=" & set "TOOL_%%i=" & set "TFLAG_%%i=0"
  set "DESK_%%i=0" & set "BLOCK_%%i=" & set "DO_CLI_%%i=0" & set "DO_DAEMON_%%i=0" & set "DO_DESK_%%i=0"
)

rem ---- state
set "PROFILE=release"
set "OUT_ARG="
set "CLEAN=0" & set "YES=0" & set "NO_MENU=0" & set "FORCE_MENU=0" & set "VERBOSE=0" & set "PLAIN=0"
set "CHECKSUMS=1" & set "OPEN_OUT=0" & set "SELFTEST=0" & set "DO_LIST=0"
set "BUNDLES_ARG="
set "C_CLI=0" & set "C_DAEMON=0" & set "C_DESKTOP=0" & set "C_UI=0" & set "C_CHECK=0"
set "COMP_GIVEN=0" & set "CHECK_TOKEN=0" & set "BARE_COMP=0" & set "PLAT_GIVEN=0"
set "OS_LIST=" & set "ARCH_LIST="
set "ARGC=0"
set "NOTEN=0" & set "MISSN=0"
set "PREP_TARGETS=" & set "PREP_TOOLS=" & set "STEPS="
set "NEED_NPM=0"
set "EXIT_BUILD=1" & set "EXIT_USAGE=2" & set "EXIT_PREREQ=3"

rem ---- host detection
set "HOST_OS=windows"
set "HOST_ARCH=x86_64"
set "_pa=%PROCESSOR_ARCHITECTURE%"
if defined PROCESSOR_ARCHITEW6432 set "_pa=%PROCESSOR_ARCHITEW6432%"
if /i "!_pa!"=="ARM64" set "HOST_ARCH=arm64"
set "HOST_IDX=-1"
for /l %%i in (0,1,6) do (
  if "!CB_OS_%%i!"=="!HOST_OS!" if "!CB_ARCH_%%i!"=="!HOST_ARCH!" set "HOST_IDX=%%i"
)

rem ---- version (first "version" / "rust-version" line of the root Cargo.toml = [workspace.package])
set "VERSION="
set "MSRV="
for /f "tokens=2 delims==" %%v in ('findstr /b /c:"version" "!ROOT!\Cargo.toml"') do if not defined VERSION set "VERSION=%%v"
for /f "tokens=2 delims==" %%v in ('findstr /b /c:"rust-version" "!ROOT!\Cargo.toml"') do if not defined MSRV set "MSRV=%%v"
rem (the quote-stripping lines stay outside of any parenthesised block: a lone quote would swallow the closing paren)
if not defined VERSION set "VERSION=0.0.0"
if not defined MSRV set "MSRV=1.80"
set "VERSION=!VERSION: =!"
set "VERSION=!VERSION:"=!"
set "MSRV=!MSRV: =!"
set "MSRV=!MSRV:"=!"

rem ---- arguments
set "ARGC=0"
:parse
if "%~1"=="" goto :parsed
set /a ARGC+=1
set "A=%~1"
if /i "!A!"=="-h" goto :do_help
if /i "!A!"=="--help" goto :do_help
if /i "!A!"=="/?" goto :do_help
if /i "!A!"=="--version" (echo build.bat !SCRIPT_VERSION! ^(Cirquora !VERSION!^) & exit /b 0)
if /i "!A!"=="--list" (set "DO_LIST=1" & shift & goto :parse)
if /i "!A!"=="--debug" (set "PROFILE=debug" & shift & goto :parse)
if /i "!A!"=="--release" (set "PROFILE=release" & shift & goto :parse)
if /i "!A!"=="--clean" (set "CLEAN=1" & shift & goto :parse)
if /i "!A!"=="-y" (set "YES=1" & shift & goto :parse)
if /i "!A!"=="--yes" (set "YES=1" & shift & goto :parse)
if /i "!A!"=="--no-menu" (set "NO_MENU=1" & shift & goto :parse)
if /i "!A!"=="--menu" (set "FORCE_MENU=1" & shift & goto :parse)
if /i "!A!"=="--verbose" (set "VERBOSE=1" & shift & goto :parse)
if /i "!A!"=="--plain" (set "PLAIN=1" & shift & goto :parse)
if /i "!A!"=="--no-checksums" (set "CHECKSUMS=0" & shift & goto :parse)
if /i "!A!"=="--selftest" (set "SELFTEST=1" & shift & goto :parse)
rem cmd.exe splits unquoted arguments at "," ";" and "=": "--component daemon,cli" arrives as three
rem arguments and "--out=DIR" as two. The list options below re-join the pieces.
if /i "!A!"=="--out" goto :opt_out
if /i "!A!"=="--bundles" goto :opt_bundles
if /i "!A!"=="--component" goto :opt_comp
if /i "!A!"=="--components" goto :opt_comp
if /i "!A!"=="--os" goto :opt_os
if /i "!A!"=="--arch" goto :opt_arch
if "!A:~0,1!"=="-" (echo error: unknown option "!A!" ^(see --help^) & exit /b !EXIT_USAGE!)
call :add_token "!A!"
if errorlevel 1 (echo error: unknown platform or target "!A!" ^(see --help^) & exit /b !EXIT_USAGE!)
shift
goto :parse

:opt_out
if "%~2"=="" (echo error: option --out needs a value & exit /b !EXIT_USAGE!)
set "OUT_ARG=%~2"
shift & shift & goto :parse
:opt_bundles
if "%~2"=="" (echo error: option --bundles needs a value & exit /b !EXIT_USAGE!)
set "LV=%~2"
shift & shift
:opt_bundles_more
call :is_bundle_tok "%~1"
if errorlevel 1 goto :opt_bundles_done
set "LV=!LV!,%~1"
shift
goto :opt_bundles_more
:opt_bundles_done
set "BUNDLES_ARG=!LV!"
goto :parse
:opt_comp
if "%~2"=="" (echo error: option --component needs a value & exit /b !EXIT_USAGE!)
set "LV=%~2"
shift & shift
:opt_comp_more
call :is_comp_tok "%~1"
if errorlevel 1 goto :opt_comp_done
set "LV=!LV!,%~1"
shift
goto :opt_comp_more
:opt_comp_done
call :set_components "!LV!"
if errorlevel 1 exit /b !EXIT_USAGE!
goto :parse
:opt_os
if "%~2"=="" (echo error: option --os needs a value & exit /b !EXIT_USAGE!)
set "LV=%~2"
shift & shift
:opt_os_more
call :norm_os "%~1"
if not defined NOS goto :opt_os_done
set "LV=!LV!,%~1"
shift
goto :opt_os_more
:opt_os_done
set "OS_LIST=!OS_LIST!,!LV!"
set "PLAT_GIVEN=1"
goto :parse
:opt_arch
if "%~2"=="" (echo error: option --arch needs a value & exit /b !EXIT_USAGE!)
set "LV=%~2"
shift & shift
:opt_arch_more
call :norm_arch "%~1"
if not defined NARCH goto :opt_arch_done
set "LV=!LV!,%~1"
shift
goto :opt_arch_more
:opt_arch_done
set "ARCH_LIST=!ARCH_LIST!,!LV!"
set "PLAT_GIVEN=1"
goto :parse

:is_comp_tok
rem errorlevel 0 when %1 is a component name (used to re-join "daemon,cli" that cmd split at the comma)
if "%~1"=="" exit /b 1
for %%c in (desktop daemon cli ui check all) do if /i "%~1"=="%%c" exit /b 0
exit /b 1

:is_bundle_tok
if "%~1"=="" exit /b 1
for %%c in (nsis msi app dmg deb rpm appimage all) do if /i "%~1"=="%%c" exit /b 0
exit /b 1

:parsed
rem --os / --arch cross product (implicit selection)
if defined OS_LIST goto :cross_product
if defined ARCH_LIST goto :cross_product
goto :cross_done
:cross_product
set "OSES=!OS_LIST:~1!"
set "ARCHS=!ARCH_LIST:~1!"
if not defined OSES set "OSES=linux,windows,macos"
if not defined ARCHS set "ARCHS=x86_64,arm64"
for %%o in (!OSES:,= !) do for %%a in (!ARCHS:,= !) do (
  call :norm_os "%%o"
  call :norm_arch "%%a"
  if not defined NOS (echo error: unknown OS "%%o" & exit /b !EXIT_USAGE!)
  if not defined NARCH (echo error: unknown arch "%%a" & exit /b !EXIT_USAGE!)
  call :idx_of "!NOS!" "!NARCH!"
  if "!IDX!"=="-1" (echo error: no such platform !NOS!-!NARCH! & exit /b !EXIT_USAGE!)
  set "SEL_!IDX!=1"
)
:cross_done

call :compute_modes
if "!DO_LIST!"=="1" goto :do_list

rem ---- output paths
if not defined OUT_ARG (set "OUT=!ROOT!\dist") else (
  pushd "!ORIG!"
  for %%i in ("!OUT_ARG!") do set "OUT=%%~fi"
  popd
)
if "!OUT:~-1!"=="\" set "OUT=!OUT:~0,-1!"
if /i "!OUT!"=="!ROOT!" (echo error: refusing to use the repository root as output directory & exit /b !EXIT_USAGE!)
set "LOGDIR=!OUT!\logs"
set "VERDIR=!OUT!\!VERSION!"
if defined CARGO_TARGET_DIR (
  pushd "!ORIG!"
  for %%i in ("!CARGO_TARGET_DIR!") do set "CARGO_TARGET_DIR=%%~fi"
  popd
  set "TD=!CARGO_TARGET_DIR!"
  set "DTD=!CARGO_TARGET_DIR!"
) else (
  set "TD=!ROOT!\target"
  set "DTD=!TAURI_DIR!\target"
)

rem ---- terminal capabilities: CR progress only when it is safe; CI / NO_COLOR / TERM=dumb / --plain / --verbose => plain lines
set "FANCY=1"
if defined CI set "FANCY=0"
if defined NO_COLOR set "FANCY=0"
if /i "!TERM!"=="dumb" set "FANCY=0"
if "!PLAIN!"=="1" set "FANCY=0"
if "!VERBOSE!"=="1" set "FANCY=0"
set "CR="
set "ESC="
set "C_R=" & set "C_G=" & set "C_RED=" & set "C_Y=" & set "C_B="
if "!FANCY!"=="1" (
  for /f %%a in ('copy /Z "!SELF!" nul') do set "CR=%%a"
  ver | findstr /c:"Version 10." /c:"Version 11." >nul 2>&1
  if not errorlevel 1 (
    for /f %%e in ('echo prompt $E ^| cmd') do set "ESC=%%e"
    if defined ESC (
      set "C_R=!ESC![0m" & set "C_G=!ESC![32m" & set "C_RED=!ESC![31m" & set "C_Y=!ESC![33m" & set "C_B=!ESC![1m"
    )
  )
  if not defined CR set "FANCY=0"
  if "!CR!"=="1" set "FANCY=0"
  if defined CR if not "!CR:~1!"=="" set "FANCY=0"
)
set "S_OK=+" & set "S_FAIL=x" & set "S_ELL=..."

rem ---- menu: no arguments, not CI, or --menu
if "!VERBOSE!"=="1" set "NO_MENU=1"
set "USE_MENU=0"
if "!FORCE_MENU!"=="1" set "USE_MENU=1"
if "!ARGC!"=="0" if "!NO_MENU!"=="0" if not defined CI set "USE_MENU=1"
if "!SELFTEST!"=="1" set "USE_MENU=0"
if "!USE_MENU!"=="1" call :menu
if "!USE_MENU!"=="1" if errorlevel 1 exit /b 130

call :set_profile_flags
call :plan_components
if errorlevel 1 exit /b !EXIT_USAGE!

if "!SELFTEST!"=="1" (
  call :build_plan
  call :print_plan
  echo selftest ok
  exit /b 0
)

call :preflight
if errorlevel 1 exit /b !EXIT_PREREQ!
call :build_plan
if not defined STEPS (
  echo Nothing to do.
  call :print_notes
  exit /b 0
)
call :print_plan
if "!USE_MENU!"=="1" (
  set "ANS=y"
  set /p "ANS=Proceed? [Y/n] "
  if /i "!ANS!"=="n" (echo Aborted. & exit /b 130)
  if /i "!ANS!"=="no" (echo Aborted. & exit /b 130)
)
echo.
if not exist "!LOGDIR!" mkdir "!LOGDIR!"
if not exist "!VERDIR!" mkdir "!VERDIR!"
set "CARGO_TERM_COLOR=never"
set "CARGO_TERM_PROGRESS_WHEN=never"
set "NO_COLOR=1"
set "FORCE_COLOR=0"

call :run_steps
if errorlevel 1 exit /b !EXIT_BUILD!
call :print_summary
if "!OPEN_OUT!"=="1" start "" explorer "!VERDIR!"
exit /b 0

rem ===========================================================================
rem help / list
rem ===========================================================================
:do_help
echo Cirquora build script ^(!VERSION!^) - Windows.  macOS/Linux: scripts/build.sh ^(identical CLI^).
echo.
echo USAGE
echo   build.bat [PLATFORM...] [OPTIONS]
echo.
echo PLATFORMS ^(default: the host platform; no arguments opens a menu^)
echo   all                       linux/windows/macos x x86_64/arm64 ^(six combos; combos this host cannot
echo                             build are skipped with a note, see "build.bat --list"^)
echo   linux ^| windows ^| macos   all architectures of one OS
echo   ^<os^>-^<arch^>               linux-x86_64 linux-arm64 windows-x86_64 windows-arm64
echo                             macos-x86_64 macos-arm64 macos-universal ^(macOS host only^)
echo   --os a,b  --arch x,y      cross product, e.g. --os linux,windows --arch x86_64,arm64
echo   check                     fmt + clippy + cargo test + UI lint/typecheck/test ^(host^)
echo   ^(arch aliases: arm64=aarch64, x86_64=x64=amd64; windows=win; macos=mac=darwin^)
echo.
echo COMPONENTS
echo   --component LIST          comma list of desktop,daemon,cli,ui,check ^(default: desktop,daemon,cli,ui^)
echo                             desktop installers only exist for NATIVE combos ^(see --list^)
echo.
echo OPTIONS
echo   --debug ^| --release       build profile ^(default release^)
echo   --out DIR                 output root ^(default dist\^); artifacts: DIR\^<version^>\^<os^>-^<arch^>\
echo   --clean                   remove old artifacts of the selected combos, UI dist, cargo outputs of Cirquora packages
echo   -y, --yes                 non-interactive: auto-install tauri-cli, npm deps, rustup targets, cargo-zigbuild
echo   --no-menu                 never show the interactive menu  ^(a set CI variable also disables it^)
echo   --menu                    force the menu
echo   --bundles LIST            Tauri bundle list override ^(default nsis,msi; ARM64: nsis^)
echo   --verbose                 stream raw output live instead of the progress view ^(not written to a log^)
echo   --plain                   no carriage-return progress bar; one line per step ^(automatic when CI is set^)
echo   --no-checksums            do not write SHA256SUMS
echo   --list                    show the platform matrix and build mode for this host
echo   --selftest                parse arguments, print the plan, build nothing
echo   --version / -h, --help
echo.
echo EXAMPLES
echo   build.bat
echo   build.bat all --yes
echo   build.bat windows-x86_64 --component daemon,cli
echo   build.bat linux windows-arm64 --debug
echo   build.bat check
echo.
echo EXIT CODES  0 ok, 1 build step failed, 2 usage error, 3 missing prerequisites, 130 aborted
echo Long paths: enable them for cargo and git ^(see docs/building.md^) if the repository path is deep.
exit /b 0

:do_list
call :print_matrix
exit /b 0

rem ===========================================================================
rem token helpers
rem ===========================================================================
:norm_os
set "NOS="
if /i "%~1"=="linux" set "NOS=linux"
if /i "%~1"=="windows" set "NOS=windows"
if /i "%~1"=="win" set "NOS=windows"
if /i "%~1"=="win32" set "NOS=windows"
if /i "%~1"=="macos" set "NOS=macos"
if /i "%~1"=="mac" set "NOS=macos"
if /i "%~1"=="darwin" set "NOS=macos"
if /i "%~1"=="osx" set "NOS=macos"
exit /b 0

:norm_arch
set "NARCH="
if /i "%~1"=="x86_64" set "NARCH=x86_64"
if /i "%~1"=="x64" set "NARCH=x86_64"
if /i "%~1"=="amd64" set "NARCH=x86_64"
if /i "%~1"=="x86-64" set "NARCH=x86_64"
if /i "%~1"=="arm64" set "NARCH=arm64"
if /i "%~1"=="aarch64" set "NARCH=arm64"
if /i "%~1"=="universal" set "NARCH=universal"
exit /b 0

:idx_of
set "IDX=-1"
for /l %%i in (0,1,6) do (
  if "!CB_OS_%%i!"=="%~1" if "!CB_ARCH_%%i!"=="%~2" set "IDX=%%i"
)
exit /b 0

:add_token
rem returns errorlevel 1 if the token is unknown
set "T=%~1"
if /i "!T!"=="all" (
  for /l %%i in (0,1,5) do set "SEL_%%i=1"
  set "PLAT_GIVEN=1"
  exit /b 0
)
if /i "!T!"=="check" (set "C_CHECK=1" & set "CHECK_TOKEN=1" & exit /b 0)
for %%c in (daemon cli ui desktop) do if /i "!T!"=="%%c" (
  if "!BARE_COMP!"=="0" (set "C_CLI=0" & set "C_DAEMON=0" & set "C_DESKTOP=0" & set "C_UI=0" & set "BARE_COMP=1")
  set "COMP_GIVEN=1"
  if /i "%%c"=="daemon" set "C_DAEMON=1"
  if /i "%%c"=="cli" set "C_CLI=1"
  if /i "%%c"=="ui" set "C_UI=1"
  if /i "%%c"=="desktop" set "C_DESKTOP=1"
  exit /b 0
)
call :norm_os "!T!"
if defined NOS (
  for %%a in (x86_64 arm64) do (
    call :idx_of "!NOS!" "%%a"
    set "SEL_!IDX!=1"
  )
  set "PLAT_GIVEN=1"
  exit /b 0
)
for /f "tokens=1,2 delims=-" %%a in ("!T!") do (
  call :norm_os "%%a"
  call :norm_arch "%%b"
)
if defined NOS if defined NARCH (
  call :idx_of "!NOS!" "!NARCH!"
  if not "!IDX!"=="-1" (
    set "SEL_!IDX!=1"
    set "EXPL_!IDX!=1"
    set "PLAT_GIVEN=1"
    exit /b 0
  )
)
exit /b 1

:set_components
set "COMP_GIVEN=1"
set "C_CLI=0" & set "C_DAEMON=0" & set "C_DESKTOP=0" & set "C_UI=0" & set "C_CHECK=0"
set "CL=%~1"
for %%c in (!CL:,= !) do (
  set "KNOWN=0"
  if /i "%%c"=="desktop" (set "C_DESKTOP=1" & set "KNOWN=1")
  if /i "%%c"=="daemon" (set "C_DAEMON=1" & set "KNOWN=1")
  if /i "%%c"=="cli" (set "C_CLI=1" & set "KNOWN=1")
  if /i "%%c"=="ui" (set "C_UI=1" & set "KNOWN=1")
  if /i "%%c"=="check" (set "C_CHECK=1" & set "KNOWN=1")
  if /i "%%c"=="all" (set "C_DESKTOP=1" & set "C_DAEMON=1" & set "C_CLI=1" & set "C_UI=1" & set "KNOWN=1")
  if "!KNOWN!"=="0" (echo error: unknown component "%%c" ^(desktop, daemon, cli, ui, check^) & exit /b 1)
)
exit /b 0

rem ===========================================================================
rem modes
rem ===========================================================================
:have
where %1 >nul 2>&1
exit /b %errorlevel%

:compute_modes
for /l %%i in (0,1,6) do (
  set "TFLAG_%%i=0" & set "DESK_%%i=0"
  if "%%i"=="!HOST_IDX!" (
    set "MODE_%%i=native" & set "TOOL_%%i=cargo" & set "DESK_%%i=1"
  ) else if "!CB_OS_%%i!"=="macos" (
    set "MODE_%%i=none" & set "TOOL_%%i="
  ) else if "!CB_OS_%%i!"=="linux" (
    set "MODE_%%i=cross" & set "TFLAG_%%i=1" & set "TOOL_%%i=zigbuild"
    call :have cargo-zigbuild
    if not errorlevel 1 (
      call :have zig
      if not errorlevel 1 set "TOOL_%%i=zigbuild"
    )
  ) else (
    rem the other Windows architecture: plain cargo with an extra rustup target, needs the MSVC tools for that arch
    set "MODE_%%i=cross" & set "TFLAG_%%i=1" & set "TOOL_%%i=cargo"
  )
)
exit /b 0

:tool_ready
rem %1 = index ; errorlevel 0 when the tool is installed
set "TR_T=!TOOL_%~1!"
if "!TR_T!"=="cargo" exit /b 0
if "!TR_T!"=="zigbuild" (
  call :have cargo-zigbuild || exit /b 1
  call :have zig || exit /b 1
  exit /b 0
)
exit /b 1

:mode_text
rem %1 = index -> MT
set "MT="
set "M=!MODE_%~1!"
if "!M!"=="native" (
  if "!TFLAG_%~1!"=="1" (set "MT=NATIVE   desktop+cli+daemon+ui (rust target !CB_TRIPLE_%~1!)") else set "MT=NATIVE   desktop+cli+daemon+ui"
)
if "!M!"=="cross" (
  call :tool_ready %~1
  if errorlevel 1 (set "MT=CROSS    cli+daemon via !TOOL_%~1! (not installed); desktop: CI-only") else set "MT=CROSS    cli+daemon via !TOOL_%~1!; desktop: CI-only"
)
if "!M!"=="none" set "MT=N/A      macOS targets need a macOS host"
exit /b 0

:print_matrix
echo Host: !HOST_OS!-!HOST_ARCH!   Cirquora !VERSION!
echo.
for /l %%i in (0,1,6) do (
  call :mode_text %%i
  set "MARK= "
  if "%%i"=="!HOST_IDX!" set "MARK=*"
  echo  !MARK! !CB_NAME_%%i!   !MT!
)
echo.
echo  * = host. NATIVE: full build. CROSS: command-line binaries only.
echo  CI-only: desktop installers ^(NSIS/MSI, DMG, AppImage/deb/rpm^) must be built on that OS: run this
echo  script there or use the GitHub Actions release workflow ^(.github/workflows/release.yml^).
exit /b 0

:set_profile_flags
if /i "!PROFILE!"=="release" (set "PDIR=release" & set "PFLAG=--release" & set "DFLAG=") else (set "PDIR=debug" & set "PFLAG=" & set "DFLAG=--debug")
exit /b 0

rem ===========================================================================
rem planning
rem ===========================================================================
:add_note
set /a NOTEN+=1
set "NOTE_!NOTEN!=%~1"
exit /b 0

:print_notes
if "!NOTEN!"=="0" exit /b 0
echo Notes
for /l %%n in (1,1,!NOTEN!) do echo   - !NOTE_%%n!
exit /b 0

:add_missing
set /a MISSN+=1
set "MISS_!MISSN!=%~1"
set "MISSH_!MISSN!=%~2"
exit /b 0

:plan_components
if "!COMP_GIVEN!"=="0" (
  if "!CHECK_TOKEN!"=="1" if "!PLAT_GIVEN!"=="0" goto :plan_defaults_done
  set "C_CLI=1" & set "C_DAEMON=1" & set "C_DESKTOP=1" & set "C_UI=1"
)
:plan_defaults_done
set "NEEDS=0"
if "!C_CLI!"=="1" set "NEEDS=1"
if "!C_DAEMON!"=="1" set "NEEDS=1"
if "!C_DESKTOP!"=="1" set "NEEDS=1"
set "ANYSEL=0"
for /l %%i in (0,1,6) do if "!SEL_%%i!"=="1" set "ANYSEL=1"
if "!NEEDS!"=="1" if "!ANYSEL!"=="0" if "!PLAT_GIVEN!"=="0" (
  if "!HOST_IDX!"=="-1" (echo error: unsupported host architecture; name a platform explicitly & exit /b 1)
  set "SEL_!HOST_IDX!=1"
)
set "DESK_ONLY=0"
if "!C_DESKTOP!"=="1" if "!C_CLI!"=="0" if "!C_DAEMON!"=="0" set "DESK_ONLY=1"
for /l %%i in (0,1,6) do (
  set "DO_CLI_%%i=0" & set "DO_DAEMON_%%i=0" & set "DO_DESK_%%i=0"
  if "!SEL_%%i!"=="1" if "!NEEDS!"=="1" (
    if "!MODE_%%i!"=="none" (
      if "!EXPL_%%i!"=="1" (
        echo error: !CB_NAME_%%i! cannot be built on this host: macOS targets need a macOS host
        exit /b 1
      )
      set "SEL_%%i=0"
      call :add_note "!CB_NAME_%%i!: skipped - macOS targets can only be built on a macOS host."
    ) else (
      if "!C_CLI!"=="1" set "DO_CLI_%%i=1"
      if "!C_DAEMON!"=="1" set "DO_DAEMON_%%i=1"
      if "!C_DESKTOP!"=="1" (
        if "!DESK_%%i!"=="1" (
          set "DO_DESK_%%i=1"
        ) else if "!DESK_ONLY!"=="1" (
          echo error: desktop installer for !CB_OS_%%i! must be built on that OS ^(use the GitHub Actions release workflow or run this script on !CB_OS_%%i!^); requested only desktop for !CB_NAME_%%i!.
          exit /b 1
        ) else (
          call :add_note "!CB_NAME_%%i!: desktop installer skipped - it must be built on !CB_OS_%%i! (use the GitHub Actions release workflow or run this script on that OS)."
        )
      )
    )
  ) else (
    if not "!NEEDS!"=="1" set "SEL_%%i=0"
  )
)
exit /b 0

rem ===========================================================================
rem prerequisites
rem ===========================================================================
:confirm
rem %~1 = prompt ; errorlevel 0 = yes
if "!YES!"=="1" exit /b 0
if defined CI exit /b 1
set "CANS="
set /p "CANS=%~1 [y/N] "
if /i "!CANS!"=="y" exit /b 0
if /i "!CANS!"=="yes" exit /b 0
exit /b 1

:preflight
set "NEED_RUST=0" & set "NEED_NODE=0" & set "NEED_TAURI=0" & set "RUST_OK=0"
if "!C_CHECK!"=="1" (set "NEED_RUST=1" & set "NEED_NODE=1")
if "!C_UI!"=="1" set "NEED_NODE=1"
for /l %%i in (0,1,6) do if "!SEL_%%i!"=="1" (
  set "NEED_RUST=1"
  if "!DO_DESK_%%i!"=="1" (set "NEED_NODE=1" & set "NEED_TAURI=1")
)
rem --- Rust
if "!NEED_RUST!"=="1" (
  call :have cargo
  if errorlevel 1 (
    call :add_missing "Rust toolchain (cargo, rustc >= !MSRV!)" "winget install Rustlang.Rustup   (or https://rustup.rs); restart the terminal afterwards"
  ) else (
    set "RV="
    for /f "tokens=2" %%v in ('rustc --version') do set "RV=%%v"
    for /f "tokens=1,2 delims=." %%a in ("!RV!") do (set "RV1=%%a" & set "RV2=%%b")
    for /f "tokens=1,2 delims=." %%a in ("!MSRV!") do (set "MV1=%%a" & set "MV2=%%b")
    set "RVOK=0"
    if !RV1! gtr !MV1! set "RVOK=1"
    if !RV1! equ !MV1! if !RV2! geq !MV2! set "RVOK=1"
    if "!RVOK!"=="1" (set "RUST_OK=1") else call :add_missing "Rust >= !MSRV! (found !RV!)" "rustup update stable"
    rustc -vV | findstr /c:"host:" | findstr /c:"msvc" >nul 2>&1
    if errorlevel 1 call :add_missing "Rust MSVC host toolchain" "rustup default stable-msvc   and install the C++ build tools: winget install Microsoft.VisualStudio.2022.BuildTools   (select the Desktop development with C++ workload)"
  )
)
rem --- Node
if "!NEED_NODE!"=="1" (
  call :have node
  if errorlevel 1 (
    call :add_missing "Node.js >= 20.19 and npm" "winget install OpenJS.NodeJS.LTS   (or https://nodejs.org)"
  ) else (
    set "NV="
    for /f "tokens=1 delims=." %%v in ('node -v') do set "NV=%%v"
    set "NV=!NV:v=!"
    if !NV! lss 20 call :add_missing "Node.js >= 20.19 (found major !NV!)" "winget install OpenJS.NodeJS.LTS"
  )
  call :have npm
  if errorlevel 1 call :add_missing "npm" "install Node.js from https://nodejs.org"
)
rem --- tauri-cli
if "!NEED_TAURI!"=="1" if "!RUST_OK!"=="1" (
  set "TV="
  for /f "tokens=2" %%v in ('cargo tauri --version 2^>nul') do set "TV=%%v"
  set "TV1="
  if defined TV for /f "tokens=1 delims=." %%a in ("!TV!") do set "TV1=%%a"
  if not "!TV1!"=="2" set "PREP_TOOLS=!PREP_TOOLS! tauri-cli"
  echo   note: the Tauri bundles need the WebView2 runtime ^(preinstalled on Windows 11; else: winget install Microsoft.EdgeWebView2Runtime^) and, for MSI, WiX ^(downloaded by tauri^).
)
rem --- per-combo cross requirements
if "!RUST_OK!"=="1" for /l %%i in (0,1,6) do if "!SEL_%%i!"=="1" call :combo_preflight %%i
rem --- blocked combos: explicit => error, implicit => skip
for /l %%i in (0,1,6) do if "!SEL_%%i!"=="1" if defined BLOCK_%%i (
  if "!EXPL_%%i!"=="1" (
    call :add_missing "!CB_NAME_%%i!: !BLOCK_%%i!" "!BLOCKH_%%i!"
  ) else (
    call :add_note "!CB_NAME_%%i!: skipped - !BLOCK_%%i!. Fix: !BLOCKH_%%i!"
  )
  set "SEL_%%i=0" & set "DO_CLI_%%i=0" & set "DO_DAEMON_%%i=0" & set "DO_DESK_%%i=0"
)
rem --- auto-installs need consent
if defined PREP_TOOLS goto :ask_install
if defined PREP_TARGETS goto :ask_install
goto :after_install
:ask_install
call :confirm "Install now:!PREP_TOOLS! !PREP_TARGETS!?"
if errorlevel 1 (
  for %%t in (!PREP_TOOLS!) do (
    if "%%t"=="tauri-cli" call :add_missing "tauri-cli v2" "cargo install tauri-cli --locked --version 2.*   (or re-run with --yes)"
    if "%%t"=="cargo-zigbuild" call :add_missing "cargo-zigbuild" "cargo install cargo-zigbuild --locked   (or re-run with --yes)"
  )
  for %%t in (!PREP_TARGETS!) do call :add_missing "rust target %%t" "rustup target add %%t   (or re-run with --yes)"
  set "PREP_TOOLS=" & set "PREP_TARGETS="
)
:after_install
rem --- npm dependencies
set "NEED_NPM=0"
if "!NEED_NODE!"=="1" if not exist "!UI_DIR!\node_modules" (
  call :confirm "UI dependencies are missing. Run npm ci in apps\desktop\ui?"
  if errorlevel 1 (
    call :add_missing "UI npm dependencies" "run npm ci in apps\desktop\ui   (or re-run with --yes)"
  ) else set "NEED_NPM=1"
)
if "!MISSN!"=="0" exit /b 0
echo Missing prerequisites:
for /l %%n in (1,1,!MISSN!) do (
  echo   x !MISS_%%n!
  echo       !MISSH_%%n!
)
exit /b 1

:combo_preflight
set "CJ=%~1"
set "SV_TOOLS=!PREP_TOOLS!" & set "SV_TARGETS=!PREP_TARGETS!"
set "BLOCK_!CJ!="
set "CT=!CB_TRIPLE_%~1!"
if "!TOOL_%~1!"=="zigbuild" (
  call :have zig
  if errorlevel 1 (
    set "BLOCK_!CJ!=zig is not installed (needed by cargo-zigbuild)"
    set "BLOCKH_!CJ!=winget install zig.zig   or   pip install ziglang   or   https://ziglang.org/download"
    exit /b 0
  )
  call :have cargo-zigbuild
  if errorlevel 1 set "PREP_TOOLS=!PREP_TOOLS! cargo-zigbuild"
)
if "!TFLAG_%~1!"=="1" (
  set "SYSROOT="
  for /f "delims=" %%s in ('rustc --print sysroot') do set "SYSROOT=%%s"
  if not exist "!SYSROOT!\lib\rustlib\!CT!" (
    call :have rustup
    if errorlevel 1 (
      set "BLOCK_!CJ!=rust target !CT! is missing and rustup is not installed"
      set "BLOCKH_!CJ!=install rustup from https://rustup.rs then: rustup target add !CT!"
      set "PREP_TOOLS=!SV_TOOLS!" & set "PREP_TARGETS=!SV_TARGETS!"
      exit /b 0
    )
    set "PREP_TARGETS=!PREP_TARGETS! !CT!"
  )
)
exit /b 0

rem ===========================================================================
rem steps
rem ===========================================================================
:build_plan
set "STEPS="
if "!CLEAN!"=="1" set "STEPS=!STEPS! clean"
for %%t in (!PREP_TOOLS!) do set "STEPS=!STEPS! prep_%%t"
if defined PREP_TARGETS set "STEPS=!STEPS! prep_targets"
if "!NEED_NPM!"=="1" set "STEPS=!STEPS! npm"
if "!C_CHECK!"=="1" set "STEPS=!STEPS! check_rust check_ui"
if "!C_UI!"=="1" set "STEPS=!STEPS! ui"
set "ANYART=0"
if "!C_UI!"=="1" set "ANYART=1"
for /l %%i in (0,1,6) do (
  if "!DO_CLI_%%i!"=="1" set "STEPS=!STEPS! cli.!CB_NAME_%%i!"
  if "!DO_DAEMON_%%i!"=="1" set "STEPS=!STEPS! daemon.!CB_NAME_%%i!"
  if "!DO_DESK_%%i!"=="1" set "STEPS=!STEPS! desktop.!CB_NAME_%%i!"
  if "!SEL_%%i!"=="1" set "ANYART=1"
)
if "!CHECKSUMS!"=="1" if "!ANYART!"=="1" set "STEPS=!STEPS! checksums"
if defined STEPS set "STEPS=!STEPS:~1!"
exit /b 0

:step_info
rem %1 = id -> LABEL, WEIGHT
set "SI=%~1"
set "LABEL=%~1" & set "WEIGHT=5"
if "!SI!"=="clean" (set "LABEL=Cleaning" & set "WEIGHT=2")
if "!SI!"=="prep_tauri-cli" (set "LABEL=Installing tauri-cli" & set "WEIGHT=40")
if "!SI!"=="prep_cargo-zigbuild" (set "LABEL=Installing cargo-zigbuild" & set "WEIGHT=25")
if "!SI!"=="prep_targets" (set "LABEL=Adding rust targets" & set "WEIGHT=5")
if "!SI!"=="npm" (set "LABEL=Installing UI dependencies" & set "WEIGHT=8")
if "!SI!"=="check_rust" (set "LABEL=Rust checks (fmt, clippy, tests)" & set "WEIGHT=40")
if "!SI!"=="check_ui" (set "LABEL=UI checks (lint, typecheck, tests)" & set "WEIGHT=10")
if "!SI!"=="ui" (set "LABEL=Building UI" & set "WEIGHT=8")
if "!SI!"=="checksums" (set "LABEL=Writing SHA256SUMS" & set "WEIGHT=2")
if "!SI:~0,4!"=="cli." (set "LABEL=Building cli !SI:~4!" & set "WEIGHT=15")
if "!SI:~0,7!"=="daemon." (set "LABEL=Building daemon !SI:~7!" & set "WEIGHT=25")
if "!SI:~0,8!"=="desktop." (set "LABEL=Bundling desktop !SI:~8!" & set "WEIGHT=40")
exit /b 0

:print_plan
echo !C_B!Cirquora !VERSION!!C_R!  host !HOST_OS!-!HOST_ARCH!  profile !PROFILE!
set "COMPS="
if "!C_DESKTOP!"=="1" set "COMPS=!COMPS! desktop"
if "!C_DAEMON!"=="1" set "COMPS=!COMPS! daemon"
if "!C_CLI!"=="1" set "COMPS=!COMPS! cli"
if "!C_UI!"=="1" set "COMPS=!COMPS! ui"
if "!C_CHECK!"=="1" set "COMPS=!COMPS! check"
echo Components:!COMPS!
for /l %%i in (0,1,6) do if "!SEL_%%i!"=="1" (
  set "WHAT="
  if "!DO_DESK_%%i!"=="1" set "WHAT=!WHAT! desktop"
  if "!DO_DAEMON_%%i!"=="1" set "WHAT=!WHAT! daemon"
  if "!DO_CLI_%%i!"=="1" set "WHAT=!WHAT! cli"
  echo   !CB_NAME_%%i!: !MODE_%%i! -!WHAT!
)
echo Output: !VERDIR!
echo Steps: !STEPS!
if not "!NOTEN!"=="0" for /l %%n in (1,1,!NOTEN!) do echo   note: !NOTE_%%n!
exit /b 0

rem ===========================================================================
rem menu (plain "set /p"; Enter on every question = accept the shown default)
rem ===========================================================================
:menu
echo !C_B!Cirquora !VERSION!!C_R!  host: !HOST_OS!-!HOST_ARCH!
echo.
set "ANYSEL=0"
for /l %%i in (0,1,6) do if "!SEL_%%i!"=="1" set "ANYSEL=1"
if "!ANYSEL!"=="0" if not "!HOST_IDX!"=="-1" set "SEL_!HOST_IDX!=1"
:menu1
echo Step 1/3  Platforms  ^(number toggles; a = all six, h = host only, Enter = next, q = quit^)
for /l %%i in (0,1,6) do (
  set /a N=%%i+1
  set "BOX=[ ]"
  if "!SEL_%%i!"=="1" set "BOX=[x]"
  set "HM="
  if "%%i"=="!HOST_IDX!" set "HM= (host)"
  call :mode_text %%i
  echo   !BOX! !N!^) !CB_NAME_%%i!!HM!  !MT!
)
set "ANS="
set /p "ANS=> "
if not defined ANS goto :menu1_done
if /i "!ANS!"=="q" (echo Aborted. & exit /b 1)
if /i "!ANS!"=="a" (
  for /l %%i in (0,1,5) do set "SEL_%%i=1"
  set "SEL_6=0"
  goto :menu1
)
if /i "!ANS!"=="h" (
  for /l %%i in (0,1,6) do set "SEL_%%i=0"
  if not "!HOST_IDX!"=="-1" set "SEL_!HOST_IDX!=1"
  goto :menu1
)
set "BAD=0"
for %%t in (!ANS:,= !) do (
  set "OK=0"
  for /l %%i in (0,1,6) do (
    set /a N=%%i+1
    if "%%t"=="!N!" (
      set "OK=1"
      if "!SEL_%%i!"=="1" (set "SEL_%%i=0") else set "SEL_%%i=1"
    )
  )
  if "!OK!"=="0" set "BAD=1"
)
if "!BAD!"=="1" echo Invalid input; enter numbers 1-7, a, h, q or just Enter.
goto :menu1
:menu1_done
for /l %%i in (0,1,6) do set "EXPL_%%i=!SEL_%%i!"
echo.
set "C_CLI=1" & set "C_DAEMON=1" & set "C_DESKTOP=1" & set "C_UI=1" & set "C_CHECK=0"
:menu2
echo Step 2/3  Components  ^(number toggles, Enter = next^)
call :cbox !C_DESKTOP! & echo   !CBX! 1^) desktop   Tauri installers ^(native combos only^)
call :cbox !C_DAEMON! & echo   !CBX! 2^) daemon    cirquora-daemon
call :cbox !C_CLI! & echo   !CBX! 3^) cli       cirquora
call :cbox !C_UI! & echo   !CBX! 4^) ui        frontend dist
call :cbox !C_CHECK! & echo   !CBX! 5^) check     fmt + clippy + tests + UI lint/typecheck/test
set "ANS="
set /p "ANS=> "
if not defined ANS goto :menu2_done
if /i "!ANS!"=="q" (echo Aborted. & exit /b 1)
set "BAD=0"
for %%t in (!ANS:,= !) do (
  set "OK=0"
  if "%%t"=="1" (set "OK=1" & call :flip C_DESKTOP)
  if "%%t"=="2" (set "OK=1" & call :flip C_DAEMON)
  if "%%t"=="3" (set "OK=1" & call :flip C_CLI)
  if "%%t"=="4" (set "OK=1" & call :flip C_UI)
  if "%%t"=="5" (set "OK=1" & call :flip C_CHECK)
  if "!OK!"=="0" set "BAD=1"
)
if "!BAD!"=="1" echo Invalid input; enter numbers 1-5 or just Enter.
goto :menu2
:menu2_done
set "COMP_GIVEN=1"
echo.
:menu3
echo Step 3/3  Profile and extras  ^(p = toggle profile, c = clean first, s = checksums, o = open output, Enter = next^)
echo   profile: !PROFILE!    clean first: !CLEAN!    checksums: !CHECKSUMS!    open output: !OPEN_OUT!   ^(1 = yes, 0 = no^)
set "ANS="
set /p "ANS=> "
if not defined ANS exit /b 0
if /i "!ANS!"=="q" (echo Aborted. & exit /b 1)
set "BAD=0"
for %%t in (!ANS:,= !) do (
  set "OK=0"
  if /i "%%t"=="p" (set "OK=1" & if /i "!PROFILE!"=="release" (set "PROFILE=debug") else set "PROFILE=release")
  if /i "%%t"=="c" (set "OK=1" & call :flip CLEAN)
  if /i "%%t"=="s" (set "OK=1" & call :flip CHECKSUMS)
  if /i "%%t"=="o" (set "OK=1" & call :flip OPEN_OUT)
  if "!OK!"=="0" set "BAD=1"
)
if "!BAD!"=="1" echo Invalid input; use p, c, s, o or just Enter.
goto :menu3

:cbox
if "%~1"=="1" (set "CBX=[x]") else set "CBX=[ ]"
exit /b 0
:flip
if "!%~1!"=="1" (set "%~1=0") else set "%~1=1"
exit /b 0

rem ===========================================================================
rem running steps with a progress bar
rem ===========================================================================
:now
rem NOWS = seconds since midnight (handles leading zeros)
for /f "tokens=1-3 delims=:.,; " %%a in ("%TIME: =0%") do (
  set /a NOWS=(1%%a-100)*3600+(1%%b-100)*60+(1%%c-100)
)
exit /b 0

:fmt_dur
rem %1 seconds -> DUR
set /a "_m=%~1/60, _s=%~1%%60"
if !_m! gtr 0 (
  if !_s! lss 10 (set "DUR=!_m!m 0!_s!s") else set "DUR=!_m!m !_s!s"
) else set "DUR=%~1s"
exit /b 0

:fmt_clock
rem %1 seconds -> CLK mm:ss
set /a "_m=%~1/60, _s=%~1%%60"
if !_m! lss 10 set "_m=0!_m!"
if !_s! lss 10 set "_s=0!_s!"
set "CLK=!_m!:!_s!"
exit /b 0

:draw
rem uses CUR_W, DONE_W, TOTAL_W, STEP_S, RUN_S, CUR_N, N_STEPS, LABEL, FRAME
call :now
set /a EL=NOWS-STEP_S
if !EL! lss 0 set /a EL+=86400
set /a EXPW=CUR_W*2
if !EXPW! lss 6 set EXPW=6
set "E2=!EL!"
if !E2! gtr !EXPW! set "E2=!EXPW!"
set /a CREEP=90*E2/EXPW
set /a PCT=(DONE_W*100+CUR_W*CREEP)/TOTAL_W
if !PCT! gtr 99 set PCT=99
set /a FILLED=PCT*24/100
set "FULL=########################"
set "EMPTY=------------------------"
set "BAR=!EMPTY!"
rem (a zero-length substring is avoided on purpose)
if !FILLED! gtr 0 for %%f in (!FILLED!) do set "BAR=!FULL:~0,%%f!!EMPTY:~%%f!"
set /a FRAME=(FRAME+1)%%4
set "SPF=|/-\"
for %%f in (!FRAME!) do set "SP=!SPF:~%%f,1!"
set /a TOT=NOWS-RUN_S
if !TOT! lss 0 set /a TOT+=86400
call :fmt_clock !TOT!
set "PCTS=  !PCT!"
set "PCTS=!PCTS:~-3!"
set "LINE=[!BAR!] !PCTS!%%  step !CUR_N!/!N_STEPS!  !SP! !LABEL!!S_ELL!  !CLK!"
<nul set /p "=!CR!!LINE!      "
exit /b 0

:run_steps
set "N_STEPS=0" & set "TOTAL_W=0"
for %%s in (!STEPS!) do (
  set /a N_STEPS+=1
  call :step_info "%%s"
  set /a TOTAL_W+=WEIGHT
)
set "DONE_W=0" & set "CUR_N=0" & set "FRAME=0"
call :now
set "RUN_S=!NOWS!"
for %%s in (!STEPS!) do (
  set /a CUR_N+=1
  call :run_one "%%s"
  if errorlevel 1 exit /b 1
)
if "!FANCY!"=="1" echo [########################] 100%%  !N_STEPS!/!N_STEPS! steps
exit /b 0

:run_one
set "ID=%~1"
call :step_info "!ID!"
set "CUR_W=!WEIGHT!"
set "LOG=!LOGDIR!\!ID!.log"
set "RCF=!LOGDIR!\!ID!.rc"
if exist "!RCF!" del /q "!RCF!"
> "!LOG!" echo.
call :now
set "STEP_S=!NOWS!"
if "!VERBOSE!"=="1" (
  echo !C_B![!CUR_N!/!N_STEPS!] !LABEL!!C_R!
  cmd /d /c ""!SELF!" --_step !ID!" <nul
  goto :run_done
)
if "!FANCY!"=="0" echo [!CUR_N!/!N_STEPS!] !LABEL!!S_ELL!
start "" /b cmd /d /c ""!SELF!" --_step !ID!" >"!LOG!" 2>&1 <nul
:run_wait
if exist "!RCF!" goto :run_done
if "!FANCY!"=="1" call :draw
rem ping is the robust 1-second sleep: "timeout" fails when stdin is redirected
ping -n 2 127.0.0.1 >nul 2>&1
goto :run_wait
:run_done
rem the rc file may still be being written: give it a moment, then read
set "RC=1"
if exist "!RCF!" set /p RC=<"!RCF!"
call :now
set /a DUR_S=NOWS-STEP_S
if !DUR_S! lss 0 set /a DUR_S+=86400
call :fmt_dur !DUR_S!
if "!FANCY!"=="1" <nul set /p "=!CR!                                                                                                    !CR!"
if "!RC!"=="0" (
  echo   !C_G!!S_OK!!C_R! !LABEL!  !DUR!
  set /a DONE_W+=CUR_W
  exit /b 0
)
echo   !C_RED!!S_FAIL!!C_R! !LABEL!  !DUR!
echo.
echo Step failed: !LABEL! ^(exit !RC!^)
echo Last 25 lines of !LOG!:
echo ----------------------------------------------------------------
call :tail "!LOG!" 25
echo ----------------------------------------------------------------
echo Full log: !LOG!
exit /b 1

:tail
rem %1 = file, %2 = number of lines. Delayed expansion off so "!" in logs survives.
setlocal DisableDelayedExpansion
set "TF=%~1"
set "TN=%~2"
set "TOTALL=0"
for /f %%c in ('find /c /v "" ^< "%TF%"') do set "TOTALL=%%c"
set /a TSKIP=TOTALL-TN
rem (no parenthesised block here: log lines may contain anything)
if %TSKIP% leq 0 goto :tail_all
for /f "usebackq skip=%TSKIP% delims=" %%l in ("%TF%") do echo(%%l
endlocal
exit /b 0
:tail_all
for /f "usebackq delims=" %%l in ("%TF%") do echo(%%l
endlocal
exit /b 0

rem ===========================================================================
rem summary
rem ===========================================================================
:print_summary
echo.
echo !C_B!Summary!C_R!  Cirquora !VERSION! ^(!PROFILE!^)
for /l %%i in (0,1,6) do if "!SEL_%%i!"=="1" if exist "!VERDIR!\!CB_NAME_%%i!\" (
  echo.
  echo   !CB_NAME_%%i!  ^(!MODE_%%i!^)
  echo     ARTIFACT                                          SIZE  PATH
  for %%f in ("!VERDIR!\!CB_NAME_%%i!\*") do call :print_file "%%~nxf" "%%~zf" "%%~ff"
)
if "!C_UI!"=="1" if exist "!VERDIR!\ui-dist\" (
  echo.
  echo     ui-dist\  ^(directory^)  !VERDIR!\ui-dist
)
if exist "!VERDIR!\SHA256SUMS" (
  echo.
  echo   Checksums: !VERDIR!\SHA256SUMS
)
echo.
call :print_notes
echo   Logs: !LOGDIR!
exit /b 0

:print_file
rem %1 name, %2 bytes, %3 path
set "PN=%~1                                                  "
set "PN=!PN:~0,44!"
set "SZ=%~2"
set "PP=%~3"
set /a "MB=SZ/1048576, FR=(SZ%%1048576)*10/1048576"
set "SZT=!MB!.!FR! MiB"
if !MB! equ 0 (set /a "KB=SZ/1024" & set "SZT=!KB! KiB")
set "SZT=            !SZT!"
set "SZT=!SZT:~-12!"
echo     !PN! !SZT!  !PP!
exit /b 0

rem ===========================================================================
rem internal step runner (re-invoked by run_one in a child cmd; all state comes from the environment)
rem ===========================================================================
:internal_entry
setlocal EnableDelayedExpansion
set "ID=%~2"
call :dispatch "!ID!"
set "RCX=!ERRORLEVEL!"
rem write the rc file under a temp name and rename it: the parent must never see a half-written file
> "!RCF!.tmp" echo !RCX!
move /y "!RCF!.tmp" "!RCF!" >nul
exit /b !RCX!

:dispatch
set "DID=%~1"
set "DK=" & set "DN="
for /f "tokens=1,* delims=." %%a in ("!DID!") do (set "DK=%%a" & set "DN=%%b")
cd /d "!ROOT!"
if "!DID!"=="clean" goto :s_clean
if "!DID!"=="prep_targets" goto :s_prep_targets
if "!DID:~0,5!"=="prep_" goto :s_prep_tool
if "!DID!"=="npm" goto :s_npm
if "!DID!"=="check_rust" goto :s_check_rust
if "!DID!"=="check_ui" goto :s_check_ui
if "!DID!"=="ui" goto :s_ui
if "!DK!"=="cli" (set "PKG=cirquora-cli" & set "BIN=cirquora" & goto :s_bin)
if "!DK!"=="daemon" (set "PKG=cirquora-daemon" & set "BIN=cirquora-daemon" & goto :s_bin)
if "!DK!"=="desktop" goto :s_desktop
if "!DID!"=="checksums" goto :s_checksums
echo unknown step !DID!
exit /b 1

:s_clean
for /l %%i in (0,1,6) do if "!SEL_%%i!"=="1" if exist "!VERDIR!\!CB_NAME_%%i!" rmdir /s /q "!VERDIR!\!CB_NAME_%%i!"
if exist "!UI_DIR!\dist" rmdir /s /q "!UI_DIR!\dist"
echo $ cargo clean !PFLAG! -p cirquora-cli -p cirquora-daemon
cargo clean !PFLAG! -p cirquora-cli -p cirquora-daemon
if "!C_DESKTOP!"=="1" (
  cd /d "!TAURI_DIR!"
  echo $ cargo clean !PFLAG! -p cirquora-desktop
  cargo clean !PFLAG! -p cirquora-desktop
)
exit /b 0

:s_prep_targets
echo $ rustup target add !PREP_TARGETS!
rustup target add !PREP_TARGETS!
exit /b !ERRORLEVEL!

:s_prep_tool
set "CRATE=!DID:~5!"
if "!CRATE!"=="tauri-cli" (
  echo $ cargo install tauri-cli --version "^2" --locked
  cargo install tauri-cli --version "^2" --locked
) else (
  echo $ cargo install !CRATE! --locked
  cargo install !CRATE! --locked
)
exit /b !ERRORLEVEL!

:s_npm
cd /d "!UI_DIR!"
echo $ npm ci --no-audit --no-fund
call npm ci --no-audit --no-fund
exit /b !ERRORLEVEL!

:s_check_rust
echo $ cargo fmt --all -- --check
cargo fmt --all -- --check
if errorlevel 1 exit /b 1
echo $ cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked -- -D warnings
if errorlevel 1 exit /b 1
echo $ cargo test --workspace --locked
cargo test --workspace --locked
exit /b !ERRORLEVEL!

:s_check_ui
cd /d "!UI_DIR!"
echo $ npm run lint
call npm run lint
if errorlevel 1 exit /b 1
echo $ npm run typecheck
call npm run typecheck
if errorlevel 1 exit /b 1
echo $ npm test
call npm test
exit /b !ERRORLEVEL!

:s_ui
cd /d "!UI_DIR!"
echo $ npm run build
call npm run build
if errorlevel 1 exit /b 1
if not exist "!VERDIR!" mkdir "!VERDIR!"
if exist "!VERDIR!\ui-dist" rmdir /s /q "!VERDIR!\ui-dist"
xcopy "!UI_DIR!\dist" "!VERDIR!\ui-dist\" /e /i /y /q >nul
exit /b !ERRORLEVEL!

:find_combo
rem %1 = name -> CJ
set "CJ=-1"
for /l %%i in (0,1,6) do if "!CB_NAME_%%i!"=="%~1" set "CJ=%%i"
exit /b 0

:s_bin
call :find_combo "!DN!"
set "T=!CB_TRIPLE_%CJ%!"
set "DEST=!VERDIR!\!DN!"
if not exist "!DEST!" mkdir "!DEST!"
set "EXE="
if "!CB_OS_%CJ%!"=="windows" set "EXE=.exe"
if "!CB_OS_%CJ%!"=="macos" (echo macOS targets cannot be built on Windows & exit /b 1)
if "!TOOL_%CJ%!"=="zigbuild" (
  if not defined CIRQUORA_GLIBC set "CIRQUORA_GLIBC=2.17"
  echo $ cargo zigbuild --locked !PFLAG! --target !T!.!CIRQUORA_GLIBC! -p !PKG!
  cargo zigbuild --locked !PFLAG! --target !T!.!CIRQUORA_GLIBC! -p !PKG!
  if errorlevel 1 exit /b 1
  set "SRC=!TD!\!T!\!PDIR!\!BIN!!EXE!"
) else if "!TFLAG_%CJ%!"=="1" (
  echo $ cargo build --locked !PFLAG! --target !T! -p !PKG!
  cargo build --locked !PFLAG! --target !T! -p !PKG!
  if errorlevel 1 exit /b 1
  set "SRC=!TD!\!T!\!PDIR!\!BIN!!EXE!"
) else (
  echo $ cargo build --locked !PFLAG! -p !PKG!
  cargo build --locked !PFLAG! -p !PKG!
  if errorlevel 1 exit /b 1
  set "SRC=!TD!\!PDIR!\!BIN!!EXE!"
)
if not exist "!SRC!" (echo expected binary not found: !SRC! & exit /b 1)
copy /y "!SRC!" "!DEST!\!BIN!!EXE!" >nul
if errorlevel 1 exit /b 1
echo artifact: !DEST!\!BIN!!EXE!
exit /b 0

:s_desktop
call :find_combo "!DN!"
set "T=!CB_TRIPLE_%CJ%!"
set "DEST=!VERDIR!\!DN!"
if not exist "!DEST!" mkdir "!DEST!"
set "BUNDLES=!BUNDLES_ARG!"
if not defined BUNDLES (
  if "!CB_ARCH_%CJ%!"=="arm64" (set "BUNDLES=nsis") else set "BUNDLES=nsis,msi"
)
set "BDIR=!DTD!\!PDIR!\bundle"
if "!TFLAG_%CJ%!"=="1" set "BDIR=!DTD!\!T!\!PDIR!\bundle"
rem remove stale installers so only fresh ones are collected
if exist "!BDIR!\nsis" del /q "!BDIR!\nsis\*.exe" >nul 2>&1
if exist "!BDIR!\msi" del /q "!BDIR!\msi\*.msi" >nul 2>&1
cd /d "!TAURI_DIR!"
rem Whole-system service: stage the five helper binaries (release build, builds only, installs nothing) so the bundle carries
rem them under system\bin. wintun.dll + wintun.dll.sha256 must already be in src-tauri\helper-bin (pinned, see
rem scripts/system/wintun-pin.sh); without them the bundle is built without the helper binaries and says so.
set "HCONF="
set "HB=!TAURI_DIR!\helper-bin"
set "HTF="
if "!TFLAG_%CJ%!"=="1" set "HTF=--target !T!"
set "HPD=!TD!\release"
if "!TFLAG_%CJ%!"=="1" set "HPD=!TD!\!T!\release"
if exist "!HB!\wintun.dll" if exist "!HB!\wintun.dll.sha256" (
  echo $ cargo build --locked --release !HTF! helper binaries
  pushd "!ROOT!"
  cargo build --locked --release !HTF! -p cirquora-netd -p cirquora-daemon -p cirquora-system --bin cirquora-netd --bin cirquora-restore --bin cirquora-gateway --bin cirquora-daemon --bin cirquora-svc-check
  if errorlevel 1 exit /b 1
  popd
  for %%b in (cirquora-netd cirquora-restore cirquora-gateway cirquora-daemon cirquora-svc-check) do copy /y "!HPD!\%%b.exe" "!HB!\%%b.exe" >nul
  set "HCONF=--config tauri.helper-bin.windows.conf.json"
) else (
  echo note: !HB!\wintun.dll[.sha256] missing: building WITHOUT the whole-system service binaries
)
rem NOTE: never pass --features mock-engine here; release bundles must use the real engines.
if "!TFLAG_%CJ%!"=="1" (
  echo $ cargo tauri build !DFLAG! --target !T! --bundles !BUNDLES! !HCONF! --ci
  cargo tauri build !DFLAG! --target !T! --bundles !BUNDLES! !HCONF! --ci
) else (
  echo $ cargo tauri build !DFLAG! --bundles !BUNDLES! !HCONF! --ci
  cargo tauri build !DFLAG! --bundles !BUNDLES! !HCONF! --ci
)
if errorlevel 1 exit /b 1
set "NB=0"
for %%f in ("!BDIR!\nsis\*.exe" "!BDIR!\msi\*.msi") do (
  if exist "%%~ff" (
    copy /y "%%~ff" "!DEST!\" >nul
    echo artifact: !DEST!\%%~nxf
    set /a NB+=1
  )
)
if !NB! equ 0 (echo no bundles found under !BDIR! & exit /b 1)
exit /b 0

:s_checksums
if not exist "!VERDIR!" mkdir "!VERDIR!"
> "!VERDIR!\SHA256SUMS" type nul
for /l %%i in (0,1,6) do if exist "!VERDIR!\!CB_NAME_%%i!\" (
  for %%f in ("!VERDIR!\!CB_NAME_%%i!\*") do (
    set "H="
    for /f "skip=1 tokens=* delims=" %%h in ('certutil -hashfile "%%~ff" SHA256') do if not defined H set "H=%%h"
    if not defined H (echo certutil could not hash %%~ff & exit /b 1)
    set "H=!H: =!"
    >> "!VERDIR!\SHA256SUMS" echo !H!  !CB_NAME_%%i!/%%~nxf
  )
)
echo wrote !VERDIR!\SHA256SUMS ^(regular files only; ui-dist and other directories are not listed^)
exit /b 0
