#!/usr/bin/env bash
# The real daemon on KWin Wayland (Plasma's compositor), nested in an Xvfb
# window so screenshots and real pointer clicks work: placement of all nine
# anchors, click-through however the daemon was started, over / under
# full-screen windows changed while shown, exit status 75 when KWin exits.
#
# Usage: tests/e2e/kwin-wayland.sh           (needs a compositor: skipped with HX_QA_NO_DISPLAY=1)
# Needs: kwin_wayland (5.27+), Xvfb, xdotool, xwininfo, dbus-run-session,
#        ImageMagick, python3; release binaries; horalux-platform examples
#        (wl_click_logger).
. "$(dirname "$0")/lib.sh"
. "$(dirname "$0")/clock-checks.sh"
need_display kwin_wayland Xvfb xdotool xwininfo xdpyinfo dbus-run-session convert import python3
need_bins wl_click_logger
# LEFTOVERS (lib.sh's cleanup), BGC and DAEMON_ENV (clock-checks.sh) are
# read by the sourced helpers.
# shellcheck disable=SC2034
LEFTOVERS=1
# shellcheck disable=SC2034
SW=1280 SH=720 BGC=000000
start_xvfb 1400x900
XDISPLAY=$DISPLAY
export XDG_RUNTIME_DIR=$T/run
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
# kwin_wayland usually has a file capability that a container refuses to
# exec; a plain copy runs without it.
KWIN=$(command -v kwin_wayland)
if ! "$KWIN" --help >/dev/null 2>&1; then cp "$KWIN" "$T/kwin_wayland" && KWIN=$T/kwin_wayland; fi
SOCKNAME=wayland-hx-qa-kwin-$$
bg_log kwin dbus-run-session -- "$KWIN" --x11-display "$XDISPLAY" --width $SW --height $SH --socket "$SOCKNAME"
KWINPID=$!
for _ in $(seq 1 200); do [ -e "$XDG_RUNTIME_DIR/$SOCKNAME" ] && break; sleep 0.1; done
sleep 2
KWID=$(xwininfo -root -tree | grep -i '"KDE Wayland Compositor' | awk '{print $1}' | head -1)
[ -n "$KWID" ] || skip_all "KWin's nested window not found"
export WAYLAND_DISPLAY=$SOCKNAME
# shellcheck disable=SC2034
DAEMON_ENV="-u DISPLAY"
echo "== KWin Wayland nested in $XDISPLAY on $WAYLAND_DISPLAY (artifacts: $T)"
hx_env kwin

shot() { import -window "$KWID" "$1" 2>/dev/null; }
click() {
    xdotool mousemove --window "$KWID" 3 3 sleep 0.2 mousemove --window "$KWID" "$1" "$2" sleep 0.3 click 1
    sleep 0.5
    xdotool mousemove --window "$KWID" $((SW - 2)) $((SH - 2))
}
LOGGER_LOG=$T/logger.log
start_logger() {
    local args=("$SW"x"$SH")
    [ "${1:-}" = fullscreen ] && args+=(fullscreen)
    env -u DISPLAY "$EX/wl_click_logger" 336699 "${args[@]}" >>"$LOGGER_LOG" 2>&1 &
    LOGGER=$!
    PIDS+=("$LOGGER")
    wait_for "$LOGGER_LOG" CONFIGURED 10
    sleep 1
}
# The daemon must not fall back to the X server KWin is nested in.
hx() { env -u DISPLAY "$HX" "$@"; }

hx start >/dev/null
PIDS+=("$(daemon_pid)")
expect "backend" "$(status_field backend)" layer-shell
check_anchors "kwin-wayland"
hx stop >/dev/null
check_click_through "kwin-wayland"
check_over_fullscreen "kwin-wayland" "[BUG-5]"

# KWin exits: the daemon exits 75.
env -u DISPLAY "$HX" daemon >"$T/fg75.log" 2>&1 &
P=$!
PIDS+=("$P")
wait_daemon
kill "$KWINPID"
kill_leftovers_kwin() { local p; for p in /proc/[0-9]*; do grep -qz "^XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR\$" "$p/environ" 2>/dev/null && [ "${p#/proc/}" != "$P" ] && [ "${p#/proc/}" != $$ ] && kill "${p#/proc/}" 2>/dev/null; done; }
kill_leftovers_kwin
wait "$P"
expect "KWin killed: daemon exit status" "$?" 75

summary
