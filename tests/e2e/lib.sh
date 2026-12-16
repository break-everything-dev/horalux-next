# shellcheck shell=bash
# Shared helpers for the end-to-end tests in tests/e2e (sourced, not run).
# CFG, SOCK, ANCHORS, PICOM and the like are set here for the sourcing tests:
# shellcheck disable=SC2034
#
# Every test runs the real release binaries in a private, throw-away
# environment (HOME, XDG_* and HORALUX_* point into a temporary directory),
# so it never touches the machine's settings or a running clock. Display
# tests start their own servers on displays :85-:89 and Wayland sockets
# named wayland-hx-qa-*; everything a test starts is killed by PID on exit.
#
# Conventions:
#   * PASS/FAIL/SKIP lines; `summary` exits 1 if anything failed.
#   * A check that reproduces a known, open bug says so: "FAIL ... [BUG-N]"
#     (see docs/dev/qa-report.md). It turns into a PASS once the bug is fixed.
#   * Exit status 77 means "skipped entirely" (missing tool or display);
#     run-all.sh reports it as SKIP, not as a failure.
#   * HX_QA_NO_DISPLAY=1 skips every test that needs a display (CI).
#
# Environment:
#   HORALUX_BIN      the horalux binary (default target/release/horalux)
#   HORALUX_GUI_BIN  the GUI (default target/release/horalux-gui)
#   EXAMPLES         horalux-platform examples (x11_click_logger, wl_click_logger,
#                    wl_virtual_pointer, x11_probe); default target/debug/examples
#   KEEP=1           keep the temporary directory (screenshots, logs)

set -u
E2E_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
TARGET_DIR=${CARGO_TARGET_DIR:-$E2E_ROOT/target}
HX=${HORALUX_BIN:-$TARGET_DIR/release/horalux}
HXGUI=${HORALUX_GUI_BIN:-$TARGET_DIR/release/horalux-gui}
EX=${EXAMPLES:-$TARGET_DIR/debug/examples}
PASS=0 FAIL=0 SKIP=0
PIDS=()
T=$(mktemp -d "/tmp/hx-e2e-$(basename "$0" .sh)-XXXX")
BG_COLOR=204060

cleanup() {
    local i
    for ((i = ${#PIDS[@]} - 1; i >= 0; i--)); do kill "${PIDS[i]}" 2>/dev/null; done
    sleep 0.3
    for i in "${PIDS[@]}"; do kill -9 "$i" 2>/dev/null; done
    [ "${LEFTOVERS:-0}" = 1 ] && kill_leftovers
    if [ "${KEEP:-0}" = 1 ] || [ "$FAIL" -gt 0 ]; then
        echo "   (artifacts kept in $T)"
    else
        rm -rf "$T"
    fi
    return 0
}
trap cleanup EXIT

ok() { echo "PASS  $*"; PASS=$((PASS + 1)); }
ko() { echo "FAIL  $*"; FAIL=$((FAIL + 1)); }
skip() { echo "SKIP  $*"; SKIP=$((SKIP + 1)); }
check() { local name=$1; shift; if "$@"; then ok "$name"; else ko "$name"; fi; }
expect() { if [ "$2" = "$3" ]; then ok "$1 (got $2)"; else ko "$1 (expected $3, got $2)"; fi; }
summary() {
    echo "== $(basename "$0"): $PASS passed, $FAIL failed, $SKIP skipped"
    [ "$FAIL" -eq 0 ]
}
skip_all() { echo "SKIP  $(basename "$0"): $*"; exit 77; }
bg() { "$@" & PIDS+=($!); }
# bg with stdout and stderr in $T/NAME.log
bg_log() { local name=$1; shift; "$@" >"$T/$name.log" 2>&1 & PIDS+=($!); }
need() { local t; for t in "$@"; do command -v "$t" >/dev/null 2>&1 || skip_all "needs $t"; done; }
need_display() { [ "${HX_QA_NO_DISPLAY:-0}" = 1 ] && skip_all "needs a display (HX_QA_NO_DISPLAY=1)"; need "$@"; }
need_bins() {
    [ -x "$HX" ] || skip_all "build first: cargo build --release -p horalux ($HX missing)"
    local e
    for e in "$@"; do
        case $e in
            gui) [ -x "$HXGUI" ] || skip_all "build first: cargo build --release -p horalux-gui" ;;
            *) [ -x "$EX/$e" ] || skip_all "build first: cargo build -p horalux-platform --examples ($EX/$e missing)" ;;
        esac
    done
}

# A private Horalux environment in $T/NAME (call again to switch). Exports
# everything `horalux` reads; the display variables are left to the caller.
hx_env() {
    local name=$1
    HXE=$T/$name
    mkdir -p "$HXE"/{home,config/horalux,data,state,cache,rt}
    chmod 700 "$HXE/rt"
    export HOME=$HXE/home XDG_CONFIG_HOME=$HXE/config XDG_DATA_HOME=$HXE/data \
        XDG_STATE_HOME=$HXE/state XDG_CACHE_HOME=$HXE/cache \
        HORALUX_RUNTIME_DIR=$HXE/rt/horalux HORALUX_NO_SYSTEMD=1 NO_COLOR=1
    unset HORALUX_CONFIG HORALUX_SOCKET HORALUX_BACKEND
    # HX_BACKEND=none for headless tests; display tests leave it unset (auto).
    [ -n "${HX_BACKEND:-}" ] && export HORALUX_BACKEND=$HX_BACKEND
    CFG=$XDG_CONFIG_HOME/horalux/config.toml
    SOCK=$HORALUX_RUNTIME_DIR/horalux.sock
}
hx() { "$HX" "$@"; }
# The pid the daemon wrote into its lock file.
daemon_pid() { tr -d '\n' <"$HORALUX_RUNTIME_DIR/daemon.lock" 2>/dev/null; }
wait_daemon() { local i; for i in $(seq 1 100); do hx status >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }
# A field of `horalux --json status`.
status_field() { hx --json status 2>/dev/null | python3 -c "import json,sys; d=json.load(sys.stdin); v=d.get('$1'); print(json.dumps(v) if isinstance(v,(list,dict)) else v)"; }
# Wait until FILE contains PATTERN (up to SECONDS).
wait_for() { local i; for i in $(seq 1 $(($3 * 10))); do grep -q -- "$2" "$1" 2>/dev/null && return 0; sleep 0.1; done; return 1; }
# Context switches (voluntary + involuntary) and CPU ticks of a process.
ctx_switches() { awk '/ctxt_switches/ {s += $2} END {print s}' "/proc/$1/status"; }
cpu_ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }

# --------------------------------------------------------------- pixels
# Colour of one pixel, lowercase rrggbb.
pixel() { convert "$1" -alpha off -format "%[hex:p{$2,$3}]" info: 2>/dev/null | cut -c1-6 | tr 'A-F' 'a-f'; }
near() { # rrggbb rrggbb [tolerance per channel]
    local a=$1 b=$2 t=${3:-4} i d
    [ ${#a} -eq 6 ] || return 1
    for i in 0 2 4; do d=$((16#${a:i:2} - 16#${b:i:2})); [ ${d#-} -le "$t" ] || return 1; done
}
# Bounding box "WxH+X+Y" of the pixels that clearly differ from the solid
# background colour $2: a glass panel and its text, but not its soft shadow
# (which stays within ~6 % of the background).
nonbg_bbox() { convert "$1" -alpha off -fuzz "${3:-8%}" -fill black -opaque "#$2" -fill white +opaque black -format '%@' info: 2>/dev/null; }
# Top-left of a W x H box anchored with offset (OX, OY) on a SW x SH screen.
expected_pos() { # anchor ox oy w h sw sh
    local a=$1 ox=$2 oy=$3 w=$4 h=$5 sw=$6 sh=$7 x y
    case $a in
        top-left | left | bottom-left) x=$ox ;;
        top-right | right | bottom-right) x=$((sw - w - ox)) ;;
        *) x=$(((sw - w) / 2 + ox)) ;;
    esac
    case $a in
        top-left | top | top-right) y=$oy ;;
        bottom-left | bottom | bottom-right) y=$((sh - h - oy)) ;;
        *) y=$(((sh - h) / 2 + oy)) ;;
    esac
    echo "$x $y"
}
ANCHORS="top-left top top-right left center right bottom-left bottom bottom-right"

# ------------------------------------------------------------- displays
# A free X display number in 85..89 (the QA range), or nothing.
free_display() {
    local n
    for n in 85 86 87 88 89; do
        [ -e "/tmp/.X$n-lock" ] || [ -e "/tmp/.X11-unix/X$n" ] || { echo "$n"; return 0; }
    done
    return 1
}
# Start Xvfb on a free QA display (W x H); exports DISPLAY.
start_xvfb() { # [WxH]
    local n
    n=$(free_display) || skip_all "no free display in :85-:89"
    bg_log xvfb Xvfb ":$n" -screen 0 "${1:-1280x720}x24" +extension COMPOSITE -nolisten tcp -noreset
    export DISPLAY=:$n
    unset WAYLAND_DISPLAY
    local i
    for i in $(seq 1 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
    xdpyinfo >/dev/null 2>&1 || skip_all "Xvfb :$n did not start"
    [ -x "$EX/x11_probe" ] && "$EX/x11_probe" root-bg "$BG_COLOR" >/dev/null 2>&1
    return 0
}
start_picom() { bg_log picom picom --backend xrender --shadow --no-fading-openclose; PICOM=$!; sleep 1; }
xshot() { import -window root "$1" 2>/dev/null; }
xclicks() { grep -c '^CLICK' "$1" 2>/dev/null || true; }
# Click at root coordinates (X11).
xclick() { xdotool mousemove "$1" "$2" sleep 0.2 click 1; sleep 0.3; }
# Number of `horalux daemon` processes of this environment (same runtime dir).
count_daemons() {
    local p n=0
    for p in /proc/[0-9]*; do
        [ "$({ tr '\0' ' ' <"$p/cmdline"; } 2>/dev/null)" = "$HX daemon " ] || continue
        grep -qz "^HORALUX_RUNTIME_DIR=$HORALUX_RUNTIME_DIR\$" "$p/environ" 2>/dev/null && n=$((n + 1))
    done
    echo "$n"
}
# Kill what a session left behind outside our PIDS (dbus-run-session's bus,
# at-spi): processes whose environment names this test's display or runtime dir.
kill_leftovers() {
    local p
    for p in /proc/[0-9]*; do
        [ "${p#/proc/}" = $$ ] && continue
        if { [ -n "${DISPLAY:-}" ] && grep -qz "^DISPLAY=$DISPLAY\$" "$p/environ" 2>/dev/null; } ||
            grep -qz "^XDG_RUNTIME_DIR=$T/" "$p/environ" 2>/dev/null; then
            kill "${p#/proc/}" 2>/dev/null
        fi
    done
    return 0
}
