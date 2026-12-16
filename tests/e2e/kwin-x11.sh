#!/usr/bin/env bash
# The real daemon on KDE Plasma's X11 window manager: Xvfb + kwin_x11.
# Placement of all nine anchors, click-through however the daemon was
# started, staying above a window that is raised and activated, over / under
# full-screen windows changed while shown.
#
# Usage: tests/e2e/kwin-x11.sh               (needs a display: skipped with HX_QA_NO_DISPLAY=1)
# Needs: kwin_x11, Xvfb, xdotool, dbus-run-session, ImageMagick, python3;
#        release binaries; horalux-platform examples (x11_click_logger, x11_probe).
. "$(dirname "$0")/lib.sh"
. "$(dirname "$0")/clock-checks.sh"
need_display kwin_x11 Xvfb xdotool xdpyinfo dbus-run-session convert import python3
need_bins x11_click_logger x11_probe
# LEFTOVERS (lib.sh's cleanup) and BGC (clock-checks.sh) are read by the
# sourced helpers.
# shellcheck disable=SC2034
LEFTOVERS=1
# shellcheck disable=SC2034
SW=1280 SH=720 BGC=$BG_COLOR
start_xvfb ${SW}x$SH
QT_QPA_PLATFORM=xcb bg_log kwin dbus-run-session -- kwin_x11 --replace
for _ in $(seq 1 100); do xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q 'window id' && break; sleep 0.1; done
sleep 2
echo "== kwin_x11 on $DISPLAY (artifacts: $T)"
hx_env kwinx11

shot() { xshot "$1"; }
click() { xclick "$1" "$2"; }
LOGGER_LOG=$T/logger.log
# Called with arguments (fullscreen) from clock-checks.sh.
# shellcheck disable=SC2120
start_logger() {
    "$EX/x11_click_logger" 0 0 "$SW" "$SH" 336699 "$@" >>"$LOGGER_LOG" 2>&1 &
    LOGGER=$!
    PIDS+=("$LOGGER")
    wait_for "$LOGGER_LOG" MAPPED 5
}

hx start >/dev/null
PIDS+=("$(daemon_pid)")
expect "backend" "$(status_field backend)" x11
check_anchors "kwin_x11"
hx stop >/dev/null
check_click_through "kwin_x11"

# KWin stacks managed windows above override-redirect ones: the clock must
# come back on top when a window is raised and activated.
hx position center --offset 0,0 >/dev/null
hx set appearance.scale 3 >/dev/null
hx start >/dev/null
start_logger
xdotool search --name click-logger windowactivate --sync 2>/dev/null
xdotool search --name click-logger windowraise 2>/dev/null
sleep 1
top=$("$EX/x11_probe" stack 2>/dev/null | awk '$3 == "viewable=yes" {print; exit}')
check "a raised, active window: the clock is still the topmost viewable window ($top)" grep -q "Horalux clock" <<<"$top"
clicks_through "kwin_x11, after the raise"
kill "$LOGGER"
hx stop >/dev/null
check_over_fullscreen "kwin_x11"

summary
