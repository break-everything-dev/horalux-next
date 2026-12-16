#!/usr/bin/env bash
# Verify the GNOME path on headless Mutter (Wayland + XWayland). Mutter has no
# layer-shell, so `auto` must pick X11 through XWayland: an override-redirect
# ARGB window with an empty input shape, placed from XWayland's RandR monitor,
# with injected clicks (org.gnome.Mutter.RemoteDesktop) passing through it to a
# native Wayland window, plus a control.
#
# Headless Mutter offers no screenshot path here (ScreenCast needs PipeWire),
# so placement is checked from the X window geometry, not from pixels.
#
# Usage: scripts/verify-gnome.sh
# Needs: mutter 42+ with Xwayland, xwininfo, a Python with PyGObject (gi).
# Build first: cargo build -p horalux-platform --examples
# Note: Mutter picks XWayland's display number itself (it cannot be told to
# use :50-:69); it is printed below.
set -u
. "$(dirname "$0")/platform/common.sh"
OUT=${OUT:-$(mktemp -d /tmp/hx-plat-gnome-XXXX)}
mkdir -p "$OUT"
SW=1280 SH=720
HERE=$(cd "$(dirname "$0")" && pwd)

PYGI=""
for py in python3 /usr/bin/python3 python3.12 python3.11; do
    if command -v "$py" >/dev/null && "$py" -c 'from gi.repository import Gio' 2>/dev/null; then PYGI=$py; break; fi
done
[ -n "$PYGI" ] || { echo "no Python with PyGObject (gi) found"; exit 2; }
rd() { "$PYGI" "$HERE/platform/mutter_rd.py" "$@" 2>>"$OUT/rd.err"; sleep 0.6; }

export XDG_RUNTIME_DIR="$OUT/run"
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
unset DISPLAY WAYLAND_DISPLAY
SOCK=wayland-hx-plat-gnome
BEFORE_LOCKS=$(printf "%s\n" /tmp/.X*-lock)
dbus-run-session -- sh -c 'echo "$DBUS_SESSION_BUS_ADDRESS" >"$0/bus"; exec mutter --headless --wayland \
    --virtual-monitor 1280x720 --wayland-display '"$SOCK" "$OUT" >"$OUT/mutter.log" 2>&1 &
PIDS+=("$!")
for _ in $(seq 1 100); do [ -e "$XDG_RUNTIME_DIR/$SOCK" ] && break; sleep 0.1; done
sleep 2
DBUS_SESSION_BUS_ADDRESS=$(cat "$OUT/bus")
export WAYLAND_DISPLAY=$SOCK DBUS_SESSION_BUS_ADDRESS
MP=$(pgrep -n -x mutter)
PIDS+=("$MP")
XLOCKS=()
for l in /tmp/.X*-lock; do [ -e "$l" ] && ! grep -qx "$l" <<<"$BEFORE_LOCKS" && XLOCKS+=("$l"); done
cleanup_gnome() {
    cleanup
    for l in "${XLOCKS[@]:-}"; do # Mutter may leave XWayland lock files behind when killed
        [ -n "$l" ] && [ -e "$l" ] && ! kill -0 "$(tr -d ' ' <"$l")" 2>/dev/null &&
            rm -f "$l" "/tmp/.X11-unix/X$(basename "$l" | tr -dc 0-9)"
    done
}
trap cleanup_gnome EXIT
# Mutter starts XWayland on demand and exports DISPLAY to its children only.
DISPLAY=$(tr '\0' '\n' <"/proc/$MP/environ" | sed -n 's/^DISPLAY=//p')
[ -z "$DISPLAY" ] && DISPLAY=$(pgrep -a Xwayland | grep -- "-auth $XDG_RUNTIME_DIR" | grep -o ' :[0-9]*' | head -1 | tr -d ' ')
XAUTHORITY=
for f in "$XDG_RUNTIME_DIR"/.mutter-Xwaylandauth.*; do [ -e "$f" ] && XAUTHORITY=$f && break; done
export DISPLAY XAUTHORITY
echo "== GNOME (Mutter) verification: WAYLAND_DISPLAY=$WAYLAND_DISPLAY XWayland DISPLAY=$DISPLAY out=$OUT"
"$EX/overlay_demo" --env >"$OUT/env.txt" 2>&1
sed 's/^/   /' "$OUT/env.txt"
check "detect: mutter, no layer-shell, XWayland, auto -> xwayland" bash -c \
    "grep -q 'compositor: *mutter' '$OUT/env.txt' && grep -q 'layer-shell: *no' '$OUT/env.txt' && grep -q 'xwayland: *yes' '$OUT/env.txt' && grep -q 'backend: *xwayland' '$OUT/env.txt'"

demo() { # log args... ; sets DEMO
    RUST_LOG=info,horalux_platform=debug "$EX/overlay_demo" "${@:2}" >"$OUT/$1.log" 2>"$OUT/$1.err" &
    DEMO=$!; PIDS+=("$DEMO")
    wait_for "$OUT/$1.log" "EVENT ready" 20
}
stop_demo() { kill "$DEMO" 2>/dev/null; wait "$DEMO" 2>/dev/null; sleep 0.3; }
geom() { # "WxH+X+Y" of our window
    local id
    id=$("$EX/x11_probe" overlay | head -1)
    xwininfo -id "$id" 2>/dev/null | awk '/Absolute upper-left X/ {x=$NF} /Absolute upper-left Y/ {y=$NF}
        /^ *Width/ {w=$NF} /^ *Height/ {h=$NF} END {print w "x" h "+" x "+" y}'
}
clicks() { grep -c '^CLICK' "$OUT/logger.log" 2>/dev/null || true; }

for a in $ANCHORS; do
    demo "anchor-$a" --anchor "$a" --offset 30,20 --seconds 4 || { ko "$a: overlay did not start"; continue; }
    sleep 0.5
    read -r x y <<<"$(expected_pos "$a" 30 20 240 80 $SW $SH)"
    expect "anchor $a +30+20: window geometry" "$(geom)" "240x80+$x+$y"
    stop_demo
done

env -u DISPLAY "$EX/wl_click_logger" 996633 ${SW}x${SH} >"$OUT/logger.log" 2>&1 &
PIDS+=("$!")
wait_for "$OUT/logger.log" CONFIGURED 10
sleep 1
demo main --anchor center --offset 0,0 --size 400x200 --seconds 120 || ko "overlay did not start"
sleep 1
check "auto backend is xwayland" grep -q 'EVENT backend xwayland' "$OUT/main.log"
WID=$("$EX/x11_probe" overlay | head -1)
xwininfo -id "$WID" >"$OUT/xwininfo.txt" 2>&1
check "override-redirect ARGB window on XWayland" bash -c \
    "grep -q 'Override Redirect State: yes' '$OUT/xwininfo.txt' && grep -q 'Depth: 32' '$OUT/xwininfo.txt'"
check "empty input shape" bash -c "'$EX/x11_probe' shape $WID | grep -q '^input=0 '"
b=$(clicks); rd click:100,100; a=$(clicks)
expect "sanity: a click outside the overlay reaches the Wayland window" $((a - b)) 1
b=$(clicks); rd click:640,360 click:441,300 click:800,300 click:460,360; a=$(clicks)
expect "click-through: clicks on the XWayland overlay reach the Wayland window" $((a - b)) 4
stop_demo
# Control: an ordinary X11 window on top does take clicks.
"$EX/x11_click_logger" 440 260 400 200 336699 x-control >"$OUT/x-control.log" &
PIDS+=("$!")
wait_for "$OUT/x-control.log" MAPPED 10
sleep 1.5
b=$(clicks); bx=$(grep -c '^CLICK' "$OUT/x-control.log"); rd click:640,360
expect "control: an ordinary X11 window above takes the click (X window / Wayland window)" \
    "$(($(grep -c '^CLICK' "$OUT/x-control.log") - bx))/$(($(clicks) - b))" 1/0

summary "GNOME (Mutter)"
