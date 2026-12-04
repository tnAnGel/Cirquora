#!/usr/bin/env bash
# Cirquora build script for macOS and Linux (bash 3.2+). Windows twin: scripts/build.bat (same CLI).
#
#   scripts/build.sh                       interactive menu (TTY) / host platform, all components (no TTY)
#   scripts/build.sh all                   every platform in the matrix (skips what this host cannot build)
#   scripts/build.sh linux windows-arm64   OS group and/or <os>-<arch> combos
#   scripts/build.sh linux-x86_64 --component daemon
#   scripts/build.sh --help
#
# Raw tool output never reaches the terminal: it goes to <out>/logs/<step>.log.
# POSIX-ish tools only; no sudo; nothing is written outside the repo, --out and the cargo/npm caches.
# shellcheck disable=SC2004,SC2086,SC2329
# (SC2004: array index style; SC2086: unquoted numeric tests; SC2329: functions reached via traps)
set -euo pipefail

SCRIPT_VERSION=2
EXIT_BUILD=1
EXIT_USAGE=2
EXIT_PREREQ=3

# ---------------------------------------------------------------- locations
ORIG_PWD=$(pwd)
SCRIPT_PATH=$0
case $SCRIPT_PATH in /*) ;; *) SCRIPT_PATH=$ORIG_PWD/$SCRIPT_PATH ;; esac
ROOT=$(cd "$(dirname "$SCRIPT_PATH")/.." && pwd -P)
UI_DIR=$ROOT/apps/desktop/ui
TAURI_DIR=$ROOT/apps/desktop/src-tauri

# ---------------------------------------------------------------- matrix data
# index: 0 linux-x86_64  1 linux-arm64  2 windows-x86_64  3 windows-arm64
#        4 macos-x86_64  5 macos-arm64  6 macos-universal (optional, macOS host only)
NCB=7
CB_NAME=(linux-x86_64 linux-arm64 windows-x86_64 windows-arm64 macos-x86_64 macos-arm64 macos-universal)
CB_OS=(linux linux windows windows macos macos macos)
CB_ARCH=(x86_64 arm64 x86_64 arm64 x86_64 arm64 universal)
CB_TRIPLE=(x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-msvc aarch64-pc-windows-msvc x86_64-apple-darwin aarch64-apple-darwin universal-apple-darwin)

# ---------------------------------------------------------------- state
PROFILE=release
OUT_ARG=
CLEAN=0
YES=0
NO_MENU=0
FORCE_MENU=0
VERBOSE=0
PLAIN=0
CHECKSUMS=1
OPEN_OUT=0
SELFTEST=0
BUNDLES_ARG=
C_CLI=0; C_DAEMON=0; C_DESKTOP=0; C_UI=0; C_CHECK=0
COMP_GIVEN=0
CHECK_TOKEN=0
BARE_COMP=0
PLAT_GIVEN=0
OS_LIST=
ARCH_LIST=
SEL=(0 0 0 0 0 0 0)        # selected
EXPL=(0 0 0 0 0 0 0)       # named explicitly (full <os>-<arch> token)
MODE=("" "" "" "" "" "" "")   # native | cross | none
TOOL=("" "" "" "" "" "" "")   # cargo | zigbuild | xwin | cross
TFLAG=(0 0 0 0 0 0 0)      # 1 => pass --target
DESK=(0 0 0 0 0 0 0)       # desktop bundle possible on this host
BLOCK=("" "" "" "" "" "" "")  # reason a selected combo cannot be built now
DO_CLI=(0 0 0 0 0 0 0)
DO_DAEMON=(0 0 0 0 0 0 0)
DO_DESK=(0 0 0 0 0 0 0)
NOTES=""                   # newline-separated notes printed in the summary
MISSING=""                 # newline-separated "name|hint" prerequisites
PREP_TARGETS=""
PREP_TOOLS=""
STEPS=""                   # space-separated step ids
CHILD=""
CURSOR_HIDDEN=0
FANCY=0
UTF=0
C_R=; C_B=; C_G=; C_RED=; C_Y=; C_D=; C_C=
S_OK='+'; S_FAIL='x'; S_FULL='#'; S_EMPTY='-'; S_ELL='...'

# ---------------------------------------------------------------- host detection
case $(uname -s) in
  Darwin) HOST_OS=macos ;;
  Linux) HOST_OS=linux ;;
  MINGW*|MSYS*|CYGWIN*)
    printf '%s\n' 'This is a Windows shell. Use scripts\build.bat from cmd.exe instead.' >&2; exit $EXIT_USAGE ;;
  *) echo "Unsupported host OS: $(uname -s)" >&2; exit $EXIT_USAGE ;;
esac
case $(uname -m) in
  arm64|aarch64) HOST_ARCH=arm64 ;;
  x86_64|amd64) HOST_ARCH=x86_64 ;;
  *) HOST_ARCH=$(uname -m) ;;
esac
HOST_IDX=-1
i=0
while [ $i -lt $NCB ]; do
  if [ "${CB_OS[$i]}" = "$HOST_OS" ] && [ "${CB_ARCH[$i]}" = "$HOST_ARCH" ]; then HOST_IDX=$i; fi
  i=$((i + 1))
done

# ---------------------------------------------------------------- version info (no jq/python)
read_ws_key() { # key
  awk -v k="$1" '
    /^\[workspace\.package\]/ { f = 1; next }
    /^\[/ { f = 0 }
    f && $0 ~ "^" k "[ \t]*=" { gsub(/^[^"]*"|".*$/, ""); print; exit }
  ' "$ROOT/Cargo.toml"
}
VERSION=$(read_ws_key version)
MSRV=$(read_ws_key rust-version)
[ -n "$VERSION" ] || VERSION=0.0.0
[ -n "$MSRV" ] || MSRV=1.80

# ---------------------------------------------------------------- terminal capabilities
setup_term() {
  FANCY=0
  if [ -t 1 ] && [ -n "${TERM:-}" ] && [ "${TERM:-}" != dumb ] && [ -z "${NO_COLOR:-}" ] && [ "$VERBOSE" = 0 ] && [ "$PLAIN" = 0 ]; then
    FANCY=1
  fi
  UTF=0
  case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    *[Uu][Tt][Ff]-8*|*[Uu][Tt][Ff]8*) UTF=1 ;;
  esac
  if [ "$FANCY" = 1 ]; then
    C_R=$(printf '\033[0m'); C_B=$(printf '\033[1m'); C_G=$(printf '\033[32m')
    C_RED=$(printf '\033[31m'); C_Y=$(printf '\033[33m'); C_D=$(printf '\033[2m'); C_C=$(printf '\033[36m')
  else
    C_R=; C_B=; C_G=; C_RED=; C_Y=; C_D=; C_C=
  fi
  if [ "$UTF" = 1 ]; then
    S_OK='✓'; S_FAIL='✗'; S_FULL='█'; S_EMPTY='░'; S_ELL='…'
  else
    S_OK='+'; S_FAIL='x'; S_FULL='#'; S_EMPTY='-'; S_ELL='...'
  fi
}
term_cols() {
  c=$(tput cols 2>/dev/null || true)
  case $c in ''|*[!0-9]*) c=80 ;; esac
  echo "$c"
}

say() { printf '%s\n' "$*"; }
err() { printf '%s\n' "${C_RED}error:${C_R} $*" >&2; }
warn() { printf '%s\n' "${C_Y}warn:${C_R} $*" >&2; }

fmt_dur() { # seconds -> "1m 03s" / "42s"
  s=$1
  if [ "$s" -ge 60 ]; then printf '%dm %02ds' $((s / 60)) $((s % 60)); else printf '%ds' "$s"; fi
}
fmt_clock() { printf '%02d:%02d' $(($1 / 60)) $(($1 % 60)); }
fmt_size() { # bytes
  b=$1
  if [ "$b" -ge 1048576 ]; then printf '%d.%d MiB' $((b / 1048576)) $(((b % 1048576) * 10 / 1048576))
  elif [ "$b" -ge 1024 ]; then printf '%d KiB' $((b / 1024))
  else printf '%d B' "$b"; fi
}

# ---------------------------------------------------------------- help / list
usage() {
  cat <<EOF
Cirquora build script ($VERSION) - macOS / Linux.  Windows: scripts\\build.bat (identical CLI).

USAGE
  build.sh [PLATFORM...] [OPTIONS]

PLATFORMS (default: the host platform; no arguments on a terminal opens a menu)
  all                       linux/windows/macos x x86_64/arm64 (six combos; combos this host cannot
                            build are skipped with a note, see "build.sh --list")
  linux | windows | macos   all architectures of one OS
  <os>-<arch>               linux-x86_64 linux-arm64 windows-x86_64 windows-arm64
                            macos-x86_64 macos-arm64 macos-universal (macOS host only, optional)
  --os a,b  --arch x,y      cross product, e.g. --os linux,windows --arch x86_64,arm64
  check                     fmt + clippy -D warnings + cargo test + UI lint/typecheck/test (host)
  (arch aliases: arm64=aarch64, x86_64=x64=amd64; windows=win; macos=mac=darwin)

COMPONENTS
  --component LIST          comma list of desktop,daemon,cli,ui,check (default: desktop,daemon,cli,ui)
                            desktop installers only exist for NATIVE combos (see --list)

OPTIONS
  --debug | --release       build profile (default release)
  --out DIR                 output root (default dist/); artifacts: DIR/<version>/<os>-<arch>/
  --clean                   remove old artifacts of the selected combos, UI dist and cargo outputs
                            of Cirquora packages first
  -y, --yes                 non-interactive: auto-install tauri-cli, npm deps, rustup targets,
                            cargo-zigbuild / cargo-xwin
  --no-menu                 never show the interactive menu
  --menu                    force the menu (reads stdin even without a TTY)
  --bundles LIST            Tauri bundle list override (default per OS, e.g. app,dmg / nsis,msi / deb,rpm,appimage)
  --verbose                 stream raw output instead of the progress view (still logged)
  --plain                   one line per step, no in-place progress bar (automatic without a TTY)
  --no-checksums            do not write SHA256SUMS
  --list                    show the platform matrix and build mode for this host
  --selftest                parse arguments, print the plan, build nothing (for CI)
  --version                 print version
  -h, --help                this text

EXAMPLES
  build.sh                             # menu (terminal) or host platform
  build.sh all --yes
  build.sh linux-x86_64 --component daemon,cli
  build.sh windows-arm64 macos --debug
  build.sh linux --os windows --arch x86_64
  build.sh check

EXIT CODES  0 ok, 1 build step failed, 2 usage error, 3 missing prerequisites
Environment: CARGO_TARGET_DIR is honoured; NO_COLOR / TERM=dumb / non-TTY give plain line output.
EOF
}

# ---------------------------------------------------------------- argument parsing
lc() { printf '%s' "$1" | tr '[:upper:]' '[:lower:]'; }
norm_os() {
  case $(lc "$1") in
    linux) echo linux ;; windows|win|win32) echo windows ;; macos|mac|darwin|osx) echo macos ;; *) echo "" ;;
  esac
}
norm_arch() {
  case $(lc "$1") in
    x86_64|x64|amd64|x86-64) echo x86_64 ;; arm64|aarch64) echo arm64 ;; universal) echo universal ;; *) echo "" ;;
  esac
}
idx_of() { # os arch -> index or -1
  j=0; r=-1
  while [ $j -lt $NCB ]; do
    if [ "${CB_OS[$j]}" = "$1" ] && [ "${CB_ARCH[$j]}" = "$2" ]; then r=$j; fi
    j=$((j + 1))
  done
  echo $r
}
select_os_all_arch() { # os explicit
  for a in x86_64 arm64; do
    j=$(idx_of "$1" "$a"); SEL[$j]=1
  done
}
add_platform_token() { # token
  t=$(lc "$1")
  if [ "$t" = all ]; then
    for j in 0 1 2 3 4 5; do SEL[$j]=1; done
    PLAT_GIVEN=1; return 0
  fi
  case $t in
    daemon|cli|ui|desktop)  # convenience: bare component word == --component (accumulating)
      if [ "$BARE_COMP" = 0 ]; then C_CLI=0; C_DAEMON=0; C_DESKTOP=0; C_UI=0; BARE_COMP=1; fi
      COMP_GIVEN=1
      case $t in daemon) C_DAEMON=1 ;; cli) C_CLI=1 ;; ui) C_UI=1 ;; desktop) C_DESKTOP=1 ;; esac
      return 0 ;;
  esac
  if [ "$t" = check ]; then C_CHECK=1; CHECK_TOKEN=1; return 0; fi
  o=$(norm_os "$t")
  if [ -n "$o" ]; then select_os_all_arch "$o"; PLAT_GIVEN=1; return 0; fi
  # <os>-<arch>
  o=$(norm_os "${t%%-*}")
  a=$(norm_arch "${t#*-}")
  if [ -n "$o" ] && [ -n "$a" ]; then
    j=$(idx_of "$o" "$a")
    if [ "$j" -ge 0 ]; then SEL[$j]=1; EXPL[$j]=1; PLAT_GIVEN=1; return 0; fi
  fi
  return 1
}
set_components() { # comma list
  COMP_GIVEN=1
  C_CLI=0; C_DAEMON=0; C_DESKTOP=0; C_UI=0; C_CHECK=0
  oldifs=$IFS; IFS=,; set -- $1; IFS=$oldifs
  for c in "$@"; do
    case $(lc "$c") in
      desktop) C_DESKTOP=1 ;; daemon) C_DAEMON=1 ;; cli) C_CLI=1 ;; ui) C_UI=1 ;; check) C_CHECK=1 ;;
      all) C_DESKTOP=1; C_DAEMON=1; C_CLI=1; C_UI=1 ;;
      '') ;;
      *) err "unknown component '$c' (desktop, daemon, cli, ui, check)"; exit $EXIT_USAGE ;;
    esac
  done
}
need_val() { # opt remaining-args-count
  if [ "$2" -lt 2 ]; then err "option $1 needs a value"; exit $EXIT_USAGE; fi
}

parse_args() {
  ARGC=$#
  while [ $# -gt 0 ]; do
    case $1 in
      -h|--help) usage; exit 0 ;;
      --version) echo "build.sh $SCRIPT_VERSION (Cirquora $VERSION)"; exit 0 ;;
      --list) DO_LIST=1 ;;
      --debug) PROFILE=debug ;;
      --release) PROFILE=release ;;
      --out) need_val "$1" $#; OUT_ARG=$2; shift ;;
      --out=*) OUT_ARG=${1#--out=} ;;
      --clean) CLEAN=1 ;;
      -y|--yes) YES=1 ;;
      --no-menu) NO_MENU=1 ;;
      --menu) FORCE_MENU=1 ;;
      --verbose) VERBOSE=1 ;;
      --plain) PLAIN=1 ;;
      --no-checksums) CHECKSUMS=0 ;;
      --selftest) SELFTEST=1 ;;
      --bundles) need_val "$1" $#; BUNDLES_ARG=$2; shift ;;
      --bundles=*) BUNDLES_ARG=${1#--bundles=} ;;
      --component|--components) need_val "$1" $#; set_components "$2"; shift ;;
      --component=*|--components=*) set_components "${1#*=}" ;;
      --os) need_val "$1" $#; OS_LIST=$OS_LIST,$2; PLAT_GIVEN=1; shift ;;
      --os=*) OS_LIST=$OS_LIST,${1#--os=}; PLAT_GIVEN=1 ;;
      --arch) need_val "$1" $#; ARCH_LIST=$ARCH_LIST,$2; PLAT_GIVEN=1; shift ;;
      --arch=*) ARCH_LIST=$ARCH_LIST,${1#--arch=}; PLAT_GIVEN=1 ;;
      -*) err "unknown option '$1' (see --help)"; exit $EXIT_USAGE ;;
      *)
        if ! add_platform_token "$1"; then
          err "unknown platform or target '$1' (see --help)"; exit $EXIT_USAGE
        fi ;;
    esac
    shift
  done
  # --os x --arch y cross product (implicit selection)
  if [ -n "$OS_LIST$ARCH_LIST" ]; then
    oses=${OS_LIST#,}; archs=${ARCH_LIST#,}
    [ -n "$oses" ] || oses=linux,windows,macos
    [ -n "$archs" ] || archs=x86_64,arm64
    oldifs=$IFS; IFS=,
    for o in $oses; do
      no=$(norm_os "$o"); [ -n "$no" ] || { IFS=$oldifs; err "unknown OS '$o'"; exit $EXIT_USAGE; }
      for a in $archs; do
        na=$(norm_arch "$a"); [ -n "$na" ] || { IFS=$oldifs; err "unknown arch '$a'"; exit $EXIT_USAGE; }
        j=$(idx_of "$no" "$na")
        if [ "$j" -lt 0 ]; then IFS=$oldifs; err "no such platform: $no-$na"; exit $EXIT_USAGE; fi
        SEL[$j]=1
      done
    done
    IFS=$oldifs
  fi
}
DO_LIST=0

# ---------------------------------------------------------------- mode computation (per combo, host-dependent)
have() { command -v "$1" >/dev/null 2>&1; }
# zig from PATH, or the PyPI package (pip install ziglang), which cargo-zigbuild also finds
# clang-cl (LLVM) for cargo-xwin: Homebrew's llvm is keg-only, Debian puts it in /usr/lib/llvm-*/bin
find_llvm() {
  have clang-cl && return 0
  for d in /opt/homebrew/opt/llvm/bin /usr/local/opt/llvm/bin /usr/lib/llvm-*/bin; do
    if [ -x "$d/clang-cl" ]; then PATH=$d:$PATH; export PATH; return 0; fi
  done
  return 1
}
have_zig() { have zig || python3 -m ziglang version >/dev/null 2>&1; }

compute_modes() {
  find_llvm || true
  j=0
  while [ $j -lt $NCB ]; do
    os=${CB_OS[$j]};
    TFLAG[$j]=0; DESK[$j]=0
    if [ "$j" = "$HOST_IDX" ]; then
      MODE[$j]=native; TOOL[$j]=cargo; DESK[$j]=1
    elif [ "$os" = macos ] && [ "$HOST_OS" = macos ]; then
      MODE[$j]=native; TOOL[$j]=cargo; DESK[$j]=1; TFLAG[$j]=1
    elif [ "$os" = macos ]; then
      MODE[$j]=none; TOOL[$j]=
    elif [ "$os" = linux ]; then
      MODE[$j]=cross; TFLAG[$j]=1
      if have cargo-zigbuild && have_zig; then TOOL[$j]=zigbuild
      elif have cross && have docker; then TOOL[$j]=cross
      else TOOL[$j]=zigbuild; fi
    else # windows
      MODE[$j]=cross; TFLAG[$j]=1
      TOOL[$j]=xwin
    fi
    j=$((j + 1))
  done
}
tool_ready() { # idx -> 0 if the cross tool is installed
  case ${TOOL[$1]} in
    cargo) return 0 ;;
    zigbuild) have cargo-zigbuild && have_zig ;;
    cross) have cross && have docker ;;
    xwin) have cargo-xwin ;;
    *) return 1 ;;
  esac
}
mode_text() { # idx
  j=$1
  case ${MODE[$j]} in
    native)
      if [ "${TFLAG[$j]}" = 1 ]; then echo "NATIVE   desktop+cli+daemon+ui (rust target ${CB_TRIPLE[$j]})"
      else echo "NATIVE   desktop+cli+daemon+ui"; fi ;;
    cross) echo "CROSS    cli+daemon via ${TOOL[$j]}$(tool_ready "$j" || printf ' (not installed)'); desktop: CI-only" ;;
    none) echo "N/A      macOS targets need a macOS host" ;;
  esac
}

print_matrix() {
  say "Host: $HOST_OS-$HOST_ARCH   Cirquora $VERSION"
  say ""
  j=0
  while [ $j -lt $NCB ]; do
    mark=" "; [ "$j" = "$HOST_IDX" ] && mark="*"
    printf ' %s %-16s %s\n' "$mark" "${CB_NAME[$j]}" "$(mode_text $j)"
    j=$((j + 1))
  done
  say ""
  say " * = host. NATIVE: full build. CROSS: command-line binaries only."
  say " CI-only: desktop installers (NSIS/MSI, DMG, AppImage/deb/rpm) must be built on that OS: run this"
  say " script there or use the GitHub Actions release workflow (.github/workflows/release.yml)."
}

# ---------------------------------------------------------------- output paths
resolve_paths() {
  if [ -z "$OUT_ARG" ]; then OUT=$ROOT/dist
  else
    case $OUT_ARG in /*) OUT=$OUT_ARG ;; *) OUT=$ORIG_PWD/$OUT_ARG ;; esac
  fi
  OUT=${OUT%/}
  case $OUT in ''|/|"$ROOT") err "refusing to use '$OUT' as output directory"; exit $EXIT_USAGE ;; esac
  LOGDIR=$OUT/logs
  VERDIR=$OUT/$VERSION
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    case $CARGO_TARGET_DIR in /*) ;; *) CARGO_TARGET_DIR=$ORIG_PWD/$CARGO_TARGET_DIR ;; esac
    export CARGO_TARGET_DIR
    TD=$CARGO_TARGET_DIR; DTD=$CARGO_TARGET_DIR
  else
    TD=$ROOT/target; DTD=$TAURI_DIR/target
  fi
  set_profile_flags
}
set_profile_flags() {
  if [ "$PROFILE" = release ]; then PDIR=release; PFLAG=--release; DFLAG=; else PDIR=debug; PFLAG=; DFLAG=--debug; fi
}

# ---------------------------------------------------------------- interactive helpers
is_tty_in() { [ -t 0 ]; }
confirm() { # prompt -> 0 yes
  if [ "$YES" = 1 ]; then return 0; fi
  if ! is_tty_in; then return 1; fi
  printf '%s [y/N] ' "$1"
  ans=
  read -r ans || { echo; return 1; }
  case $ans in y|Y|yes|YES|Yes) return 0 ;; *) return 1 ;; esac
}

ask() { # prompt var-name ; handles EOF as cancel
  printf '%s' "$1"
  REPLY_V=
  if ! read -r REPLY_V; then echo; echo "Input closed, aborting."; exit 130; fi
}

menu() {
  say "${C_B}Cirquora $VERSION${C_R}  host: $HOST_OS-$HOST_ARCH"
  say ""
  # ---- step 1: platforms
  # preselect host
  any=0; j=0
  while [ $j -lt $NCB ]; do if [ "${SEL[$j]}" = 1 ]; then any=1; fi; j=$((j + 1)); done
  if [ "$any" = 0 ] && [ "$HOST_IDX" -ge 0 ]; then SEL[$HOST_IDX]=1; fi
  while :; do
    say "${C_B}Step 1/3  Platforms${C_R}  (number toggles; a = all six, h = host only, Enter = next, q = quit)"
    j=0
    while [ $j -lt $NCB ]; do
      box='[ ]'; [ "${SEL[$j]}" = 1 ] && box='[x]'
      mark=; [ "$j" = "$HOST_IDX" ] && mark=' (host)'
      printf '  %s %d) %-16s%-7s %s\n' "$box" $((j + 1)) "${CB_NAME[$j]}" "$mark" "$(mode_text $j)"
      j=$((j + 1))
    done
    ask "> "
    case $REPLY_V in
      '') break ;;
      q|Q) echo "Aborted."; exit 130 ;;
      a|A) j=0; while [ $j -lt $NCB ]; do SEL[$j]=0; [ $j -lt 6 ] && SEL[$j]=1; j=$((j + 1)); done ;;
      h|H) j=0; while [ $j -lt $NCB ]; do SEL[$j]=0; j=$((j + 1)); done; [ "$HOST_IDX" -ge 0 ] && SEL[$HOST_IDX]=1 ;;
      *)
        bad=0
        for tok in $(printf '%s' "$REPLY_V" | tr ',' ' '); do
          case $tok in
            [1-7]) k=$((tok - 1)); if [ "${SEL[$k]}" = 1 ]; then SEL[$k]=0; else SEL[$k]=1; fi ;;
            *) bad=1 ;;
          esac
        done
        [ "$bad" = 1 ] && say "${C_Y}Invalid input; enter numbers 1-7, a, h, q or just Enter.${C_R}" ;;
    esac
  done
  # explicit: user picked each row by hand
  j=0; while [ $j -lt $NCB ]; do EXPL[$j]=${SEL[$j]}; j=$((j + 1)); done
  say ""
  # ---- step 2: components
  C_CLI=1; C_DAEMON=1; C_DESKTOP=1; C_UI=1; C_CHECK=0
  while :; do
    say "${C_B}Step 2/3  Components${C_R}  (number toggles, Enter = next)"
    cb() { if [ "$1" = 1 ]; then printf '[x]'; else printf '[ ]'; fi; }
    printf '  %s 1) desktop   Tauri app bundle (native combos only)\n' "$(cb $C_DESKTOP)"
    printf '  %s 2) daemon    cirquora-daemon\n' "$(cb $C_DAEMON)"
    printf '  %s 3) cli       cirquora\n' "$(cb $C_CLI)"
    printf '  %s 4) ui        frontend dist\n' "$(cb $C_UI)"
    printf '  %s 5) check     fmt + clippy + tests + UI lint/typecheck/test (host)\n' "$(cb $C_CHECK)"
    ask "> "
    case $REPLY_V in
      '') break ;;
      q|Q) echo "Aborted."; exit 130 ;;
      *)
        bad=0
        for tok in $(printf '%s' "$REPLY_V" | tr ',' ' '); do
          case $tok in
            1) C_DESKTOP=$((1 - C_DESKTOP)) ;; 2) C_DAEMON=$((1 - C_DAEMON)) ;; 3) C_CLI=$((1 - C_CLI)) ;;
            4) C_UI=$((1 - C_UI)) ;; 5) C_CHECK=$((1 - C_CHECK)) ;;
            *) bad=1 ;;
          esac
        done
        [ "$bad" = 1 ] && say "${C_Y}Invalid input; enter numbers 1-5 or just Enter.${C_R}" ;;
    esac
  done
  COMP_GIVEN=1
  say ""
  # ---- step 3: profile and extras
  while :; do
    say "${C_B}Step 3/3  Profile and extras${C_R}  (p = toggle profile, c = clean first, s = checksums, o = open output, Enter = next)"
    printf '  profile: %s    clean first: %s    checksums: %s    open output: %s\n' \
      "$PROFILE" "$([ $CLEAN = 1 ] && echo yes || echo no)" "$([ $CHECKSUMS = 1 ] && echo yes || echo no)" \
      "$([ $OPEN_OUT = 1 ] && echo yes || echo no)"
    ask "> "
    case $REPLY_V in
      '') break ;;
      q|Q) echo "Aborted."; exit 130 ;;
      *)
        bad=0
        for tok in $(printf '%s' "$REPLY_V" | tr ',' ' '); do
          case $tok in
            p|P) if [ "$PROFILE" = release ]; then PROFILE=debug; else PROFILE=release; fi ;;
            c|C) CLEAN=$((1 - CLEAN)) ;; s|S) CHECKSUMS=$((1 - CHECKSUMS)) ;; o|O) OPEN_OUT=$((1 - OPEN_OUT)) ;;
            *) bad=1 ;;
          esac
        done
        [ "$bad" = 1 ] && say "${C_Y}Invalid input; use p, c, s, o or just Enter.${C_R}" ;;
    esac
  done
}

# ---------------------------------------------------------------- planning
join_names() { # prints selected combo names, space separated
  r=; j=0
  while [ $j -lt $NCB ]; do
    if [ "${SEL[$j]}" = 1 ]; then r="$r ${CB_NAME[$j]}"; fi
    j=$((j + 1))
  done
  echo "${r# }"
}
add_note() { NOTES="$NOTES$1
"; }
add_missing() { MISSING="$MISSING$1|$2
"; }

plan_components() {
  if [ "$COMP_GIVEN" = 0 ]; then
    if [ "$CHECK_TOKEN" = 1 ] && [ "$PLAT_GIVEN" = 0 ]; then :; else C_CLI=1; C_DAEMON=1; C_DESKTOP=1; C_UI=1; fi
  fi
  needs=0
  if [ "$C_CLI" = 1 ] || [ "$C_DAEMON" = 1 ] || [ "$C_DESKTOP" = 1 ]; then needs=1; fi
  any=0; j=0
  while [ $j -lt $NCB ]; do if [ "${SEL[$j]}" = 1 ]; then any=1; fi; j=$((j + 1)); done
  if [ "$needs" = 1 ] && [ "$any" = 0 ] && [ "$PLAT_GIVEN" = 0 ]; then
    if [ "$HOST_IDX" -lt 0 ]; then err "unsupported host architecture $HOST_ARCH; name a platform explicitly"; exit $EXIT_USAGE; fi
    SEL[$HOST_IDX]=1
  fi
  desktop_only=0
  if [ "$C_DESKTOP" = 1 ] && [ "$C_CLI" = 0 ] && [ "$C_DAEMON" = 0 ]; then desktop_only=1; fi
  j=0
  while [ $j -lt $NCB ]; do
    DO_CLI[$j]=0; DO_DAEMON[$j]=0; DO_DESK[$j]=0
    if [ "${SEL[$j]}" = 1 ] && [ "$needs" = 1 ]; then
      name=${CB_NAME[$j]}
      if [ "${MODE[$j]}" = none ]; then
        if [ "${EXPL[$j]}" = 1 ]; then
          err "$name cannot be built on this host: macOS targets need a macOS host (Apple SDK)."
          exit $EXIT_USAGE
        fi
        SEL[$j]=0
        add_note "$name: skipped - macOS targets can only be built on a macOS host."
      else
        [ "$C_CLI" = 1 ] && DO_CLI[$j]=1
        [ "$C_DAEMON" = 1 ] && DO_DAEMON[$j]=1
        if [ "$C_DESKTOP" = 1 ]; then
          if [ "${DESK[$j]}" = 1 ]; then DO_DESK[$j]=1
          elif [ "$desktop_only" = 1 ]; then
            err "desktop installer for ${CB_OS[$j]} must be built on that OS (use the GitHub Actions release workflow or run this script on ${CB_OS[$j]}); requested only desktop for $name."
            exit $EXIT_USAGE
          else
            add_note "$name: desktop installer skipped - it must be built on ${CB_OS[$j]} (use the GitHub Actions release workflow or run this script on that OS)."
          fi
        fi
      fi
    else
      SEL[$j]=0
    fi
    j=$((j + 1))
  done
}

# -------- prerequisites
ver_ge() { # have want (major.minor[.patch]) -> 0 if have >= want
  h1=${1%%.*}; hr=${1#*.}; h2=${hr%%.*}
  w1=${2%%.*}; wr=${2#*.}; w2=${wr%%.*}
  case $h1$h2$w1$w2 in *[!0-9]*|'') return 1 ;; esac
  [ "$h1" -gt "$w1" ] && return 0
  [ "$h1" -lt "$w1" ] && return 1
  [ "$h2" -ge "$w2" ]
}
rustup_managed() { # 0 if active rustc lives in a rustup toolchain
  have rustup || return 1
  sr=$(rustc --print sysroot 2>/dev/null || true)
  case $sr in */.rustup/*|*/rustup/toolchains/*) return 0 ;; esac
  [ -n "${RUSTUP_HOME:-}" ] && case $sr in "$RUSTUP_HOME"/*) return 0 ;; esac
  return 1
}
target_installed() { # triple
  sr=$(rustc --print sysroot 2>/dev/null || true)
  [ -n "$sr" ] && [ -d "$sr/lib/rustlib/$1" ]
}
list_has() { case " $1 " in *" $2 "*) return 0 ;; esac; return 1; }

preflight() {
  need_rust=0; need_node=0; need_tauri=0; need_xcode=0
  if [ "$C_CHECK" = 1 ]; then need_rust=1; need_node=1; fi
  if [ "$C_UI" = 1 ]; then need_node=1; fi
  j=0
  while [ $j -lt $NCB ]; do
    if [ "${SEL[$j]}" = 1 ]; then
      need_rust=1
      [ "${DO_DESK[$j]}" = 1 ] && { need_node=1; need_tauri=1; }
      [ "${CB_OS[$j]}" = macos ] && need_xcode=1
    fi
    j=$((j + 1))
  done

  # --- Rust
  RUST_OK=0
  if [ "$need_rust" = 1 ]; then
    if have cargo && have rustc; then
      rv=$(rustc --version | awk '{print $2}')
      if ver_ge "$rv" "$MSRV"; then RUST_OK=1
      else add_missing "Rust >= $MSRV (found $rv)" "rustup update stable   (https://rustup.rs)"; fi
    else
      add_missing "Rust toolchain (cargo, rustc >= $MSRV)" "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   (or https://rustup.rs)"
    fi
  fi
  # --- Node
  if [ "$need_node" = 1 ]; then
    if have node && have npm; then
      nv=$(node -v | sed 's/^v//')
      nmaj=${nv%%.*}; nrest=${nv#*.}; nmin=${nrest%%.*}
      case $nmaj in ''|*[!0-9]*) nmaj=0 ;; esac
      if [ "$nmaj" -lt 20 ]; then
        add_missing "Node.js >= 20.19 (found $nv)" "$(node_hint)"
      elif [ "$nmaj" = 20 ] && [ "${nmin:-0}" -lt 19 ]; then
        warn "Node $nv is older than 20.19 (the Vite toolchain may fail); Node 22 LTS recommended."
      fi
    else
      add_missing "Node.js >= 20 and npm" "$(node_hint)"
    fi
  fi
  # --- macOS Xcode CLT
  if [ "$need_xcode" = 1 ] && [ "$HOST_OS" = macos ]; then
    xcode-select -p >/dev/null 2>&1 || add_missing "Xcode Command Line Tools" "xcode-select --install"
  fi
  # --- tauri-cli v2
  if [ "$need_tauri" = 1 ] && [ "$RUST_OK" = 1 ]; then
    tv=$(cargo tauri --version 2>/dev/null | awk '{print $2}' || true)
    case $tv in
      2.*) ;;
      *) PREP_TOOLS="$PREP_TOOLS tauri-cli" ;;
    esac
  fi
  # --- Linux desktop libs
  if [ "$need_tauri" = 1 ] && [ "$HOST_OS" = linux ]; then linux_desktop_check; fi

  # --- per-combo targets and cross tools
  if [ "$RUST_OK" = 1 ]; then
    j=0
    while [ $j -lt $NCB ]; do
      if [ "${SEL[$j]}" = 1 ]; then combo_preflight $j; fi
      j=$((j + 1))
    done
  fi
  # block handling: explicit => prerequisite error, implicit => skip with note
  j=0
  while [ $j -lt $NCB ]; do
    if [ "${SEL[$j]}" = 1 ] && [ -n "${BLOCK[$j]}" ]; then
      if [ "${EXPL[$j]}" = 1 ]; then
        add_missing "${CB_NAME[$j]}: ${BLOCK[$j]%%|*}" "${BLOCK[$j]#*|}"
      else
        add_note "${CB_NAME[$j]}: skipped - ${BLOCK[$j]%%|*}. Fix: ${BLOCK[$j]#*|}"
      fi
      SEL[$j]=0; DO_CLI[$j]=0; DO_DAEMON[$j]=0; DO_DESK[$j]=0
    fi
    j=$((j + 1))
  done
  # auto-installable things need consent
  if [ -n "$PREP_TARGETS$PREP_TOOLS" ]; then
    if ! confirm "Install now:$PREP_TOOLS$([ -n "$PREP_TARGETS" ] && printf ' rust targets:%s' "$PREP_TARGETS")?"; then
      for t in $PREP_TOOLS; do
        case $t in
          tauri-cli) add_missing "tauri-cli v2" "cargo install tauri-cli --version \"^2\" --locked   (or re-run with --yes)" ;;
          cargo-zigbuild) add_missing "cargo-zigbuild" "cargo install cargo-zigbuild --locked   (or re-run with --yes)" ;;
          cargo-xwin) add_missing "cargo-xwin" "cargo install cargo-xwin --locked   (or re-run with --yes)" ;;
        esac
      done
      for t in $PREP_TARGETS; do add_missing "rust target $t" "rustup target add $t   (or re-run with --yes)"; done
      PREP_TOOLS=; PREP_TARGETS=
    fi
  fi
  NEED_NPM=0
  if [ "$need_node" = 1 ] && have npm; then
    if [ ! -d "$UI_DIR/node_modules" ] || [ "$UI_DIR/package-lock.json" -nt "$UI_DIR/node_modules/.package-lock.json" ]; then
      if confirm "UI dependencies are missing or outdated. Run 'npm ci' in apps/desktop/ui?"; then NEED_NPM=1
      else add_missing "UI npm dependencies" "cd apps/desktop/ui && npm ci   (or re-run with --yes)"; fi
    fi
  fi

  if [ -n "$MISSING" ]; then
    say "${C_RED}Missing prerequisites:${C_R}"
    printf '%s' "$MISSING" | while IFS='|' read -r n h; do
      [ -n "$n" ] || continue
      say "  ${C_RED}${S_FAIL}${C_R} $n"
      say "      $h"
    done
    exit $EXIT_PREREQ
  fi
}

node_hint() {
  case $HOST_OS in
    macos) echo "brew install node   (or https://nodejs.org, or nvm install 22)" ;;
    *) echo "install Node 22 LTS: https://nodejs.org or nvm install 22   (Debian/Ubuntu's packaged Node is often too old)" ;;
  esac
}

linux_desktop_check() {
  miss=
  if ! have pkg-config; then miss="$miss pkg-config"; else
    for m in webkit2gtk-4.1 libsoup-3.0 gtk+-3.0 librsvg-2.0 openssl; do
      pkg-config --exists "$m" 2>/dev/null || miss="$miss $m"
    done
    if ! pkg-config --exists ayatana-appindicator3-0.1 2>/dev/null && ! pkg-config --exists appindicator3-0.1 2>/dev/null; then
      miss="$miss ayatana-appindicator3-0.1"
    fi
  fi
  have cc || have gcc || miss="$miss C-compiler"
  if [ -n "$miss" ]; then
    add_missing "Tauri system libraries (pkg-config modules missing:$miss)" \
      "Debian/Ubuntu: sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf  ;  Fedora: sudo dnf install webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel gtk3-devel openssl-devel libxdo-devel patchelf  ;  Arch: sudo pacman -S webkit2gtk-4.1 libayatana-appindicator librsvg gtk3 openssl xdotool patchelf base-devel"
  fi
}

combo_preflight() { # idx: sets BLOCK; PREP_* only grow when the combo is buildable
  sv_tools=$PREP_TOOLS; sv_targets=$PREP_TARGETS
  combo_preflight_inner "$1"
  if [ -n "${BLOCK[$1]}" ]; then PREP_TOOLS=$sv_tools; PREP_TARGETS=$sv_targets; fi
  return 0
}
combo_preflight_inner() { # idx
  j=$1
  t=${CB_TRIPLE[$j]}
  triples=$t
  [ "$t" = universal-apple-darwin ] && triples="aarch64-apple-darwin x86_64-apple-darwin"
  # cross tool
  if [ "${MODE[$j]}" = cross ]; then
    case ${TOOL[$j]} in
      zigbuild)
        if ! have_zig; then
          BLOCK[$j]="zig is not installed (needed by cargo-zigbuild)|pip3 install ziglang  OR  brew install zig  OR  https://ziglang.org/download  (one-step isolated setup of every cross tool: scripts/lib/cross-toolchain.sh install; see docs/cross-compilation.md)"
          return 0
        fi
        have cargo-zigbuild || list_has "$PREP_TOOLS" cargo-zigbuild || PREP_TOOLS="$PREP_TOOLS cargo-zigbuild" ;;
      cross) ;;
      xwin)
        if [ "$HOST_OS" = windows ]; then :; fi
        have clang-cl || { BLOCK[$j]="clang-cl (LLVM) not found, needed by cargo-xwin|macOS: brew install llvm (the script finds the keg-only /opt/homebrew/opt/llvm/bin by itself)  OR  Debian/Ubuntu: sudo apt install clang lld llvm  (cargo-xwin also downloads the MSVC CRT/SDK from Microsoft on first use: see 'cargo xwin --help')"; return 0; }
        have cargo-xwin || list_has "$PREP_TOOLS" cargo-xwin || PREP_TOOLS="$PREP_TOOLS cargo-xwin" ;;
    esac
  fi
  # rust std for each triple that needs a --target
  if [ "${TFLAG[$j]}" = 1 ]; then
    for x in $triples; do
      if ! target_installed "$x"; then
        if rustup_managed; then
          list_has "$PREP_TARGETS" "$x" || PREP_TARGETS="$PREP_TARGETS $x"
        elif have rustup; then
          BLOCK[$j]="rust target $x is missing and the active cargo is not managed by rustup (Homebrew rust?)|put the rustup toolchain first in PATH, then: rustup target add $x  (or: scripts/lib/cross-toolchain.sh install && eval \"\$(scripts/lib/cross-toolchain.sh env)\")"
          return 0
        else
          BLOCK[$j]="rust target $x is missing and rustup is not installed (Homebrew/distro rust cannot add targets)|install rustup (https://rustup.rs) and put it first in PATH, then: rustup target add $x  -- or keep your Rust and use the isolated toolchain: scripts/lib/cross-toolchain.sh install && eval \"\$(scripts/lib/cross-toolchain.sh env)\"  (docs/cross-compilation.md)"
          return 0
        fi
      fi
    done
  fi
  # macOS universal needs lipo
  if [ "$t" = universal-apple-darwin ] && ! have lipo; then
    BLOCK[$j]="lipo not found|xcode-select --install"
  fi
  return 0
}

# ---------------------------------------------------------------- steps registry
step_label() { # id
  case $1 in
    clean) echo "Cleaning" ;;
    prep_tauri-cli) echo "Installing tauri-cli" ;;
    prep_cargo-zigbuild) echo "Installing cargo-zigbuild" ;;
    prep_cargo-xwin) echo "Installing cargo-xwin" ;;
    prep_targets) echo "Adding rust targets" ;;
    npm) echo "Installing UI dependencies" ;;
    check_rust) echo "Rust checks (fmt, clippy, tests)" ;;
    check_ui) echo "UI checks (lint, typecheck, tests)" ;;
    ui) echo "Building UI" ;;
    cli:*) echo "Building cli ${1#cli:}" ;;
    daemon:*) echo "Building daemon ${1#daemon:}" ;;
    desktop:*) echo "Bundling desktop ${1#desktop:}" ;;
    checksums) echo "Writing SHA256SUMS" ;;
    *) echo "$1" ;;
  esac
}
step_weight() {
  case $1 in
    clean) echo 2 ;; prep_tauri-cli) echo 40 ;; prep_cargo-*) echo 25 ;; prep_targets) echo 5 ;;
    npm) echo 8 ;; check_rust) echo 40 ;; check_ui) echo 10 ;; ui) echo 8 ;;
    cli:*) echo 15 ;; daemon:*) echo 25 ;; desktop:*) echo 40 ;; checksums) echo 2 ;; *) echo 5 ;;
  esac
}
step_log() { printf '%s' "$1" | tr ':' '-'; }

build_plan() {
  STEPS=
  [ "$CLEAN" = 1 ] && STEPS="$STEPS clean"
  for t in $PREP_TOOLS; do STEPS="$STEPS prep_$t"; done
  [ -n "$PREP_TARGETS" ] && STEPS="$STEPS prep_targets"
  [ "${NEED_NPM:-0}" = 1 ] && STEPS="$STEPS npm"
  if [ "$C_CHECK" = 1 ]; then STEPS="$STEPS check_rust check_ui"; fi
  if [ "$C_UI" = 1 ]; then STEPS="$STEPS ui"; fi
  j=0
  while [ $j -lt $NCB ]; do
    n=${CB_NAME[$j]}
    [ "${DO_CLI[$j]}" = 1 ] && STEPS="$STEPS cli:$n"
    [ "${DO_DAEMON[$j]}" = 1 ] && STEPS="$STEPS daemon:$n"
    [ "${DO_DESK[$j]}" = 1 ] && STEPS="$STEPS desktop:$n"
    j=$((j + 1))
  done
  anyart=0
  [ "$C_UI" = 1 ] && anyart=1
  j=0; while [ $j -lt $NCB ]; do [ "${SEL[$j]}" = 1 ] && anyart=1; j=$((j + 1)); done
  if [ "$CHECKSUMS" = 1 ] && [ "$anyart" = 1 ]; then STEPS="$STEPS checksums"; fi
  STEPS=${STEPS# }
}
combo_idx() { # name
  j=0; r=-1
  while [ $j -lt $NCB ]; do [ "${CB_NAME[$j]}" = "$1" ] && r=$j; j=$((j + 1)); done
  echo $r
}

# ---------------------------------------------------------------- step implementations (run in subshells, set -e)
logcmd() { printf '$'; for a in "$@"; do printf ' %s' "$a"; done; printf '\n'; }
run() { logcmd "$@"; "$@"; }

step_clean() {
  cd "$ROOT"
  j=0
  while [ $j -lt $NCB ]; do
    if [ "${SEL[$j]}" = 1 ]; then rm -rf "${VERDIR:?}/${CB_NAME[$j]}"; fi
    j=$((j + 1))
  done
  rm -rf "$UI_DIR/dist"
  if [ "$C_CLI$C_DAEMON" != "00" ]; then
    run cargo clean $PFLAG -p cirquora-cli -p cirquora-daemon || true
  fi
  if [ "$C_DESKTOP" = 1 ]; then
    (cd "$TAURI_DIR" && run cargo clean $PFLAG -p cirquora-desktop) || true
  fi
}
step_prep_tool() { # crate
  cd "$ROOT"
  case $1 in
    tauri-cli) run cargo install tauri-cli --version "^2" --locked ;;
    *) run cargo install "$1" --locked ;;
  esac
}
step_prep_targets() {
  # shellcheck disable=SC2086
  run rustup target add $PREP_TARGETS
}
step_npm() { cd "$UI_DIR"; run npm ci --no-audit --no-fund; }
step_check_rust() {
  cd "$ROOT"
  run cargo fmt --all -- --check
  run cargo clippy --workspace --all-targets --locked -- -D warnings
  run cargo test --workspace --locked
}
step_check_ui() {
  cd "$UI_DIR"
  run npm run lint
  run npm run typecheck
  run npm test
}
step_ui() {
  cd "$UI_DIR"
  run npm run build
  mkdir -p "$VERDIR"
  rm -rf "$VERDIR/ui-dist"
  cp -R "$UI_DIR/dist" "$VERDIR/ui-dist"
}

exe_for() { if [ "${CB_OS[$1]}" = windows ]; then echo ".exe"; fi; }

cargo_one() { # idx pkg triple  (builds one triple with the combo's tool)
  j=$1; pkg=$2; tr=$3
  cd "$ROOT"
  case ${TOOL[$j]} in
    cargo)
      if [ -n "$tr" ]; then run cargo build --locked ${PFLAG:+"$PFLAG"} --target "$tr" -p "$pkg"
      else run cargo build --locked ${PFLAG:+"$PFLAG"} -p "$pkg"; fi ;;
    zigbuild) run cargo zigbuild --locked ${PFLAG:+"$PFLAG"} --target "$tr.${CIRQUORA_GLIBC:-2.17}" -p "$pkg" ;;
    xwin)
      if [ "${CB_ARCH[$j]}" = arm64 ]; then
        # windows-arm64: ring insists on plain clang for its C/asm, so use cargo-xwin's clang backend;
        # zstd-sys then picks MSVC's arm_neon.h (declares neon_* intrinsics clang cannot resolve:
        # lld-link "undefined symbol neon_ld1m_q8"), so its NEON fast paths are disabled.
        # See docs/cross-compilation.md.
        run env CFLAGS="${CFLAGS:+$CFLAGS }-DZSTD_NO_INTRINSICS" \
          cargo xwin build --locked ${PFLAG:+"$PFLAG"} --cross-compiler clang --target "$tr" -p "$pkg"
      else
        run cargo xwin build --locked ${PFLAG:+"$PFLAG"} --target "$tr" -p "$pkg"
      fi ;;
    cross) run cross build --locked ${PFLAG:+"$PFLAG"} --target "$tr" -p "$pkg" ;;
  esac
}
step_bin() { # combo pkg bin
  j=$(combo_idx "$1"); pkg=$2; bin=$3
  ex=$(exe_for "$j")
  t=${CB_TRIPLE[$j]}
  dest=$VERDIR/${CB_NAME[$j]}
  mkdir -p "$dest"
  if [ "$t" = universal-apple-darwin ]; then
    cargo_one "$j" "$pkg" aarch64-apple-darwin
    cargo_one "$j" "$pkg" x86_64-apple-darwin
    mkdir -p "$TD/universal-apple-darwin/$PDIR"
    run lipo -create -output "$TD/universal-apple-darwin/$PDIR/$bin" \
      "$TD/aarch64-apple-darwin/$PDIR/$bin" "$TD/x86_64-apple-darwin/$PDIR/$bin"
    src=$TD/universal-apple-darwin/$PDIR/$bin
  elif [ "${TFLAG[$j]}" = 1 ]; then
    cargo_one "$j" "$pkg" "$t"
    src=$TD/$t/$PDIR/$bin$ex
  else
    cargo_one "$j" "$pkg" ""
    src=$TD/$PDIR/$bin$ex
  fi
  [ -f "$src" ] || { echo "expected binary not found: $src"; exit 1; }
  cp -f "$src" "$dest/$bin$ex"
  chmod +x "$dest/$bin$ex" 2>/dev/null || true
  echo "artifact: $dest/$bin$ex"
}

default_bundles() { # idx
  case ${CB_OS[$1]} in
    macos) echo "app,dmg" ;;
    windows) if [ "${CB_ARCH[$1]}" = arm64 ]; then echo "nsis"; else echo "nsis,msi"; fi ;;
    linux)
      b=deb
      have patchelf && b="$b,appimage"
      have rpmbuild && b="$b,rpm"
      echo "$b" ;;
  esac
}
step_desktop() { # combo
  j=$(combo_idx "$1")
  t=${CB_TRIPLE[$j]}
  dest=$VERDIR/${CB_NAME[$j]}
  mkdir -p "$dest" "$LOGDIR"
  bundles=${BUNDLES_ARG:-$(default_bundles "$j")}
  marker=$LOGDIR/.desktop-$1.start
  : > "$marker"
  # Whole-system service: build the five helper binaries and stage them so the bundle carries them (resources
  # system/bin/) together with the installer scripts and units; their SHA-256 is baked in by build.rs. Linux and macOS
  # here (Windows: build.bat, which also needs a pinned wintun.dll). Builds only; nothing is installed.
  HCONF=()
  if [ "${CB_OS[$j]}" != windows ]; then
    tt=""; [ "${TFLAG[$j]}" = 1 ] && tt=$t
    [ "$t" = universal-apple-darwin ] && tt=$t
    rm -rf "$TAURI_DIR/helper-bin"
    run "$ROOT/scripts/system/stage-helper-bins.sh" ${tt:+--target "$tt"}
    HCONF=(--config tauri.helper-bin.conf.json)
  fi
  cd "$TAURI_DIR"
  # NOTE: never pass --features mock-engine here; release bundles must use the real engines.
  if [ "${TFLAG[$j]}" = 1 ]; then
    run cargo tauri build ${DFLAG:+"$DFLAG"} --target "$t" --bundles "$bundles" "${HCONF[@]+"${HCONF[@]}"}" --ci
    bdir=$DTD/$t/$PDIR/bundle
  else
    run cargo tauri build ${DFLAG:+"$DFLAG"} --bundles "$bundles" "${HCONF[@]+"${HCONF[@]}"}" --ci
    bdir=$DTD/$PDIR/bundle
  fi
  n=0
  # installers (regular files) newer than the marker
  list=$(find "$bdir" -type f \( -name '*.dmg' -o -name '*.deb' -o -name '*.rpm' -o -name '*.AppImage' -o -name '*.msi' -o -name '*.exe' \) -newer "$marker" 2>/dev/null || true)
  oldifs=$IFS; IFS='
'
  for f in $list; do
    cp -f "$f" "$dest/"; echo "artifact: $dest/$(basename "$f")"; n=$((n + 1))
  done
  IFS=$oldifs
  if [ "${CB_OS[$j]}" = macos ] && [ -d "$bdir/macos" ]; then
    for app in "$bdir"/macos/*.app; do
      [ -d "$app" ] || continue
      rm -rf "${dest:?}/$(basename "$app")"
      cp -R "$app" "$dest/"; echo "artifact: $dest/$(basename "$app")"; n=$((n + 1))
    done
  fi
  rm -f "$marker"
  [ "$n" -gt 0 ] || { echo "no bundles found under $bdir"; exit 1; }
}

sha256_line() { # file -> "hash"
  if have shasum; then shasum -a 256 "$1" | awk '{print $1}'
  elif have sha256sum; then sha256sum "$1" | awk '{print $1}'
  elif have openssl; then openssl dgst -sha256 "$1" | awk '{print $NF}'
  else echo "no sha256 tool (shasum/sha256sum/openssl)" >&2; return 1; fi
}
step_checksums() {
  mkdir -p "$VERDIR"
  : > "$VERDIR/SHA256SUMS"
  j=0
  while [ $j -lt $NCB ]; do
    d=${CB_NAME[$j]}
    if [ -d "$VERDIR/$d" ]; then
      for f in "$VERDIR/$d"/*; do
        [ -f "$f" ] || continue
        h=$(sha256_line "$f")
        printf '%s  %s/%s\n' "$h" "$d" "$(basename "$f")" >> "$VERDIR/SHA256SUMS"
      done
    fi
    j=$((j + 1))
  done
  echo "wrote $VERDIR/SHA256SUMS (regular files only; .app bundles and ui-dist/ are directories and are not listed)"
}

dispatch_step() { # id
  case $1 in
    clean) step_clean ;;
    prep_targets) step_prep_targets ;;
    prep_*) step_prep_tool "${1#prep_}" ;;
    npm) step_npm ;;
    check_rust) step_check_rust ;;
    check_ui) step_check_ui ;;
    ui) step_ui ;;
    cli:*) step_bin "${1#cli:}" cirquora-cli cirquora ;;
    daemon:*) step_bin "${1#daemon:}" cirquora-daemon cirquora-daemon ;;
    desktop:*) step_desktop "${1#desktop:}" ;;
    checksums) step_checksums ;;
    *) echo "unknown step $1"; return 1 ;;
  esac
}

# ---------------------------------------------------------------- progress UI
kill_tree() { # pid
  for c in $(pgrep -P "$1" 2>/dev/null || true); do kill_tree "$c"; done
  kill "$1" 2>/dev/null || true
}
restore_term() {
  if [ "$CURSOR_HIDDEN" = 1 ]; then printf '\033[?25h'; CURSOR_HIDDEN=0; fi
}
on_exit() { restore_term; }
on_signal() {
  if [ -n "$CHILD" ]; then kill_tree "$CHILD"; fi
  restore_term
  printf '\n%s\n' "Interrupted." >&2
  trap - EXIT
  exit 130
}

spinner_frame() { # n
  if [ "$UTF" = 1 ]; then
    case $(($1 % 10)) in 0) printf '⠋' ;; 1) printf '⠙' ;; 2) printf '⠹' ;; 3) printf '⠸' ;; 4) printf '⠼' ;;
      5) printf '⠴' ;; 6) printf '⠦' ;; 7) printf '⠧' ;; 8) printf '⠇' ;; *) printf '⠏' ;; esac
  else
    case $(($1 % 4)) in 0) printf '|' ;; 1) printf '/' ;; 2) printf -- '-' ;; *) printf '%s' "\\" ;; esac
  fi
}
make_bar() { # pct width
  filled=$(($1 * $2 / 100)); b=; k=0
  while [ $k -lt "$2" ]; do
    if [ $k -lt $filled ]; then b="$b$S_FULL"; else b="$b$S_EMPTY"; fi
    k=$((k + 1))
  done
  printf '%s' "$b"
}
draw() { # frame
  el=$((SECONDS - STEP_START))
  exp=$((CUR_W * 2)); [ $exp -lt 6 ] && exp=6
  e2=$el; [ $e2 -gt $exp ] && e2=$exp
  creep=$((90 * e2 / exp))
  pct=$(((DONE_W * 100 + CUR_W * creep) / TOTAL_W))
  [ $pct -gt 99 ] && pct=99
  cols=$(term_cols); bw=24; [ "$cols" -lt 70 ] && bw=10
  line="[$(make_bar $pct $bw)] $(printf '%3d' $pct)%  step $CUR_N/$N_STEPS  $(spinner_frame "$1") $CUR_LABEL$S_ELL  $(fmt_clock $((SECONDS - RUN_START)))"
  printf '\r\033[K%s' "$line"
}

run_steps() {
  mkdir -p "$LOGDIR"
  N_STEPS=0; TOTAL_W=0
  for s in $STEPS; do N_STEPS=$((N_STEPS + 1)); TOTAL_W=$((TOTAL_W + $(step_weight "$s"))); done
  DONE_W=0; CUR_N=0; RUN_START=$SECONDS
  if [ "$FANCY" = 1 ]; then printf '\033[?25l'; CURSOR_HIDDEN=1; fi
  for s in $STEPS; do
    CUR_N=$((CUR_N + 1)); CUR_W=$(step_weight "$s"); CUR_LABEL=$(step_label "$s")
    LOG=$LOGDIR/$(step_log "$s").log
    : > "$LOG"
    STEP_START=$SECONDS
    rc=0
    if [ "$VERBOSE" = 1 ]; then
      say "${C_B}[$CUR_N/$N_STEPS] $CUR_LABEL${C_R}"
      set +e
      ( dispatch_step "$s" ) 2>&1 </dev/null | tee "$LOG"
      rc=${PIPESTATUS[0]}
      set -e
    else
      if [ "$FANCY" = 0 ]; then say "[$CUR_N/$N_STEPS] $CUR_LABEL$S_ELL"; fi
      ( dispatch_step "$s" ) >"$LOG" 2>&1 </dev/null &
      CHILD=$!
      if [ "$FANCY" = 1 ]; then
        f=0
        while kill -0 "$CHILD" 2>/dev/null; do
          draw $f; f=$((f + 1))
          sleep 0.2 2>/dev/null || sleep 1
        done
      fi
      wait "$CHILD" || rc=$?
      CHILD=
    fi
    dur=$((SECONDS - STEP_START))
    [ "$FANCY" = 1 ] && printf '\r\033[K'
    if [ $rc -eq 0 ]; then
      say "  ${C_G}${S_OK}${C_R} $CUR_LABEL  ${C_D}$(fmt_dur $dur)${C_R}"
      DONE_W=$((DONE_W + CUR_W))
    else
      say "  ${C_RED}${S_FAIL}${C_R} $CUR_LABEL  ${C_D}$(fmt_dur $dur)${C_R}"
      restore_term
      say ""
      say "${C_RED}Step failed:${C_R} $CUR_LABEL (exit $rc)"
      say "Last 25 lines of $LOG:"
      say "----------------------------------------------------------------"
      tail -n 25 "$LOG" || true
      say "----------------------------------------------------------------"
      say "Full log: $LOG"
      exit $EXIT_BUILD
    fi
  done
  if [ "$FANCY" = 1 ]; then
    printf '[%s] 100%%  %d/%d steps  %s\n' "$(make_bar 100 24)" "$N_STEPS" "$N_STEPS" "$(fmt_clock $((SECONDS - RUN_START)))"
  fi
  restore_term
}

# ---------------------------------------------------------------- summary
dir_size_bytes() { k=$(du -sk "$1" | awk '{print $1}'); echo $((k * 1024)); }
print_summary() {
  say ""
  say "${C_B}Summary${C_R}  Cirquora $VERSION ($PROFILE)"
  total=0
  j=0
  while [ $j -lt $NCB ]; do
    d=$VERDIR/${CB_NAME[$j]}
    if [ "${SEL[$j]}" = 1 ] && [ -d "$d" ]; then
      say ""
      say "  ${C_C}${CB_NAME[$j]}${C_R}  ($(mode_text $j | awk '{print $1}'))"
      printf '    %-44s %12s  %s\n' ARTIFACT SIZE PATH
      for f in "$d"/*; do
        [ -e "$f" ] || continue
        if [ -d "$f" ]; then sz=$(dir_size_bytes "$f"); else sz=$(wc -c < "$f" | tr -d ' '); fi
        printf '    %-44s %12s  %s\n' "$(basename "$f")" "$(fmt_size "$sz")" "$f"
        total=$((total + 1))
      done
    fi
    j=$((j + 1))
  done
  if [ "$C_UI" = 1 ] && [ -d "$VERDIR/ui-dist" ]; then
    say ""
    printf '    %-44s %12s  %s\n' "ui-dist/" "$(fmt_size "$(dir_size_bytes "$VERDIR/ui-dist")")" "$VERDIR/ui-dist"
  fi
  [ -f "$VERDIR/SHA256SUMS" ] && { say ""; say "  Checksums: $VERDIR/SHA256SUMS"; }
  if [ -n "$NOTES" ]; then
    say ""
    say "${C_Y}Notes${C_R}"
    printf '%s' "$NOTES" | while IFS= read -r l; do [ -n "$l" ] && say "  - $l"; done
  fi
  say "  Logs: $LOGDIR"
  say "  Total time: $(fmt_dur $((SECONDS - T0)))"
}

print_plan() {
  say "${C_B}Cirquora $VERSION${C_R}  host $HOST_OS-$HOST_ARCH  profile $PROFILE"
  comps=
  [ "$C_DESKTOP" = 1 ] && comps="$comps desktop"; [ "$C_DAEMON" = 1 ] && comps="$comps daemon"
  [ "$C_CLI" = 1 ] && comps="$comps cli"; [ "$C_UI" = 1 ] && comps="$comps ui"; [ "$C_CHECK" = 1 ] && comps="$comps check"
  say "Components:${comps:- (none)}"
  j=0
  while [ $j -lt $NCB ]; do
    if [ "${SEL[$j]}" = 1 ]; then
      what=
      [ "${DO_DESK[$j]}" = 1 ] && what="$what desktop"; [ "${DO_DAEMON[$j]}" = 1 ] && what="$what daemon"; [ "${DO_CLI[$j]}" = 1 ] && what="$what cli"
      say "  ${CB_NAME[$j]}: $(mode_text $j | awk '{print $1}') -${what}"
    fi
    j=$((j + 1))
  done
  say "Output: $VERDIR"
  say "Steps: ${STEPS:-(none)}"
  if [ -n "$NOTES" ]; then printf '%s' "$NOTES" | while IFS= read -r l; do [ -n "$l" ] && say "  note: $l"; done; fi
}

open_out() {
  if [ "$HOST_OS" = macos ]; then open "$VERDIR" >/dev/null 2>&1 || true
  elif have xdg-open; then xdg-open "$VERDIR" >/dev/null 2>&1 || true; fi
}

# ---------------------------------------------------------------- main
T0=$SECONDS
trap on_exit EXIT
trap on_signal INT TERM

parse_args "$@"
compute_modes
if [ "$DO_LIST" = 1 ]; then print_matrix; exit 0; fi
resolve_paths

if [ "$VERBOSE" = 1 ]; then NO_MENU=1; fi
setup_term
# menu: no arguments + interactive terminal (or --menu)
if [ "$FORCE_MENU" = 1 ] || { [ "$ARGC" = 0 ] && [ "$NO_MENU" = 0 ] && [ -t 0 ] && [ -t 1 ]; }; then
  [ "$SELFTEST" = 1 ] || menu
  if [ "$SELFTEST" = 0 ]; then
    say ""
  fi
fi

set_profile_flags
plan_components
if [ "$SELFTEST" = 1 ]; then
  NEED_NPM=0
  build_plan
  print_plan
  say "selftest ok"
  exit 0
fi

preflight
build_plan
if [ -z "$STEPS" ]; then
  say "Nothing to do."
  [ -n "$NOTES" ] && printf '%s' "$NOTES" | while IFS= read -r l; do [ -n "$l" ] && say "  - $l"; done
  exit 0
fi
print_plan
if [ "$FORCE_MENU" = 1 ] || { [ "$ARGC" = 0 ] && [ "$NO_MENU" = 0 ] && [ -t 0 ] && [ -t 1 ]; }; then
  ans=
  printf 'Proceed? [Y/n] '
  read -r ans || { echo; exit 130; }
  case $ans in n|N|no|NO) echo "Aborted."; exit 130 ;; esac
fi
say ""
mkdir -p "$LOGDIR" "$VERDIR"
export CARGO_TERM_COLOR=never CARGO_TERM_PROGRESS_WHEN=never FORCE_COLOR=0 NO_COLOR=1
run_steps
print_summary
[ "$OPEN_OUT" = 1 ] && open_out
exit 0
