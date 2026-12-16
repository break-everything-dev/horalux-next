#!/usr/bin/env bash
# The real daemon on headless sway (wlroots, layer-shell): placement of all
# nine anchors, click-through however the daemon was started (real
# wl_pointer events from a virtual pointer), over / under full-screen windows
# changed while shown, fractional scale 1.5, and exit status 75 when the
# compositor goes away.
#
# Usage: tests/e2e/sway.sh                   (needs a compositor: skipped with HX_QA_NO_DISPLAY=1)
# Needs: sway 1.8+, grim, swaymsg, ImageMagick, python3; release binaries;
#        horalux-platform examples (wl_click_logger, wl_virtual_pointer).
. "$(dirname "$0")/lib.sh"
. "$(dirname "$0")/clock-checks.sh"
need_display sway swaymsg grim convert python3
need_bins wl_click_logger wl_virtual_pointer
SW=1280 SH=720 BGC=$BG_COLOR
unset DISPLAY WAYLAND_DISPLAY SWAYSOCK
export XDG_RUNTIME_DIR=$T/run
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
cat >"$T/sway.conf" <<EOF
output HEADLESS-1 resolution ${SW}x$SH position 0,0 bg #$BGC solid_color
default_border none
focus_follows_mouse no
xwayland disable
for_window [app_id="click-logger"] floating enable, resize set $SW $SH, move position 0 0
EOF
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman bg_log sway sway -c "$T/sway.conf"
SWAY=$!
for _ in $(seq 1 50); do ls "$XDG_RUNTIME_DIR"/sway-ipc.*.sock >/dev/null 2>&1 && break; sleep 0.1; done
SWAYSOCK=
for f in "$XDG_RUNTIME_DIR"/sway-ipc.*.sock; do [ -S "$f" ] && SWAYSOCK=$f; done
[ -n "$SWAYSOCK" ] || skip_all "sway did not start"
export SWAYSOCK
WLSOCK=
for f in "$XDG_RUNTIME_DIR"/wayland-[0-9]*; do
    case $f in *.lock) ;; *) [ -S "$f" ] && WLSOCK=${f##*/} && break ;; esac
done
ln -sf "$WLSOCK" "$XDG_RUNTIME_DIR/wayland-hx-qa-sway"
export WAYLAND_DISPLAY=wayland-hx-qa-sway
echo "== sway (headless) on $WAYLAND_DISPLAY (artifacts: $T)"
hx_env sway
bg_log vp "$EX/wl_virtual_pointer"
wait_for "$T/vp.log" ready 5 || skip_all "no virtual pointer"
sleep 0.5

# Screenshots with the cursor parked in the bottom-left corner. (sway's
# hide_cursor would also hide it, but it disables the virtual pointer, so it
# is only used for the anchor checks, after the clicks.)
shot() { swaymsg -q seat - cursor set 0 "$SH"; sleep 0.3; grim "$1" 2>/dev/null; }
click() {
    swaymsg -q seat - cursor set "$1" "$2"
    swaymsg -q seat - cursor press button1
    swaymsg -q seat - cursor release button1
    sleep 0.3
}
LOGGER_LOG=$T/logger.log
start_logger() {
    local args=("$SW"x"$SH")
    [ "${1:-}" = fullscreen ] && args+=(fullscreen title=fslogger)
    "$EX/wl_click_logger" 336699 "${args[@]}" >>"$LOGGER_LOG" 2>&1 &
    LOGGER=$!
    PIDS+=("$LOGGER")
    wait_for "$LOGGER_LOG" CONFIGURED 5
}

check_click_through "sway"
check_over_fullscreen "sway" "[BUG-5]"

hx start >/dev/null
PIDS+=("$(daemon_pid)")
expect "backend" "$(status_field backend)" layer-shell
# Fractional scale: offsets and the panel scale with the output.
swaymsg -q output HEADLESS-1 scale 1.5
hx position top-right --offset 24,24 >/dev/null
hx set appearance.scale 1 >/dev/null
sleep 1.5
shot "$T/scale15.png"
# The panel's 1 px outline is the brightest pixel in the last 50 columns of
# a row through the clock (padding, outline, shadow): its right edge.
row=$((24 * 3 / 2 + 20))
edge=$(convert "$T/scale15.png" -crop "50x1+$((SW - 50))+$row" +repage -depth 8 rgb:- 2>/dev/null |
    python3 -c "import sys; b = sys.stdin.buffer.read(); v = [sum(b[i:i + 3]) for i in range(0, len(b), 3)]; print($SW - 50 + v.index(max(v)))")
expect "scale 1.5: the panel's right edge is 24 logical (36 physical) px from the output edge" "$((SW - 1 - edge))" 36
swaymsg -q output HEADLESS-1 scale 1
swaymsg -q seat - hide_cursor 100
check_anchors "sway"
hx stop >/dev/null

# The compositor goes away: exit 75.
"$HX" daemon >"$T/fg75.log" 2>&1 &
P=$!
PIDS+=("$P")
wait_daemon
kill "$SWAY"
wait "$P"
expect "sway killed: daemon exit status" "$?" 75
check "  ... and its socket is removed" test ! -e "$SOCK"

summary
