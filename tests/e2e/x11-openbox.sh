#!/usr/bin/env bash
# The real daemon on X11: Xvfb + Openbox + picom (composited), then without
# the compositor (shaped). Placement of all nine anchors measured to the
# visible clock, click-through however the daemon was started, over and
# under full-screen windows (changed while shown), interval mode (window
# destroyed while hidden), and exit status 75 when the X server goes away.
#
# Usage: tests/e2e/x11-openbox.sh            (needs a display: skipped with HX_QA_NO_DISPLAY=1)
# Needs: Xvfb, openbox, picom, xdotool, ImageMagick, python3; release
#        binaries; horalux-platform examples (x11_click_logger, x11_probe).
. "$(dirname "$0")/lib.sh"
. "$(dirname "$0")/clock-checks.sh"
need_display Xvfb openbox picom xdotool xdpyinfo convert import python3
need_bins x11_click_logger x11_probe
# BGC is read by clock-checks.sh.
# shellcheck disable=SC2034
SW=1280 SH=720 BGC=$BG_COLOR
start_xvfb ${SW}x$SH
bg_log openbox openbox --sm-disable
sleep 1
start_picom
echo "== X11 Openbox + picom on $DISPLAY (artifacts: $T)"
hx_env x11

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
check_anchors "openbox+picom"
hx stop >/dev/null
check_click_through "openbox+picom"
check_over_fullscreen "openbox+picom"

# Interval mode: the overlay window exists only while the clock is shown.
hx mode interval --every 10s --for 2s --fade 0s >/dev/null
hx start >/dev/null
seen=0 gone=0
for _ in $(seq 1 24); do
    n=$("$EX/x11_probe" overlay 2>/dev/null | grep -c .)
    v=$(status_field visible)
    [ "$v" = True ] && [ "$n" -eq 1 ] && seen=$((seen + 1))
    [ "$v" = False ] && [ "$n" -eq 0 ] && gone=$((gone + 1))
    sleep 0.5
done
check "interval 10s/2s: a window while shown ($seen samples), none while hidden ($gone samples)" \
    bash -c "[ $seen -ge 2 ] && [ $gone -ge 10 ] && [ $((seen + gone)) -ge 22 ]"
hx hide >/dev/null
hx flash 2s >/dev/null
sleep 0.5
expect "flash while paused: status --json says visible" "$(status_field visible)" True
check "  ... and the text status says so too, not \"hidden\" [BUG-8]" bash -c "! '$HX' status | sed -n 2p | grep -q hidden"
sleep 2
hx mode always >/dev/null
hx show >/dev/null

# Without a compositor: shaped, still click-through.
kill "$PICOM"
sleep 1
hx position center --offset 0,0 >/dev/null
hx set appearance.scale 3 >/dev/null
check "picom stopped: status says shaped" bash -c "'$HX' status | grep -q 'no X11 compositor'"
start_logger
sleep 1
clicks_through "shaped (no compositor)"
kill "$LOGGER"
hx stop >/dev/null

# The X server goes away: exit 75 so systemd restarts the daemon.
"$HX" daemon >"$T/fg75.log" 2>&1 &
P=$!
PIDS+=("$P")
wait_daemon
kill "${PIDS[0]}" # Xvfb, started first
wait "$P"
expect "X server killed: daemon exit status" "$?" 75
check "  ... and its socket is removed" test ! -e "$SOCK"

summary
