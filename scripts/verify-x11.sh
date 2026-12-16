#!/usr/bin/env bash
# Verify the X11 backend on a virtual X server (Xvfb) with a window manager:
# placement of all 9 anchors, transparency (or the shaped fallback without a
# compositor), window properties, empty input shape, click-through with
# injected clicks (xdotool) reaching a logging window underneath, event-driven
# restacking above newly raised windows, workspaces, over_fullscreen on and
# off, compositor stop/start, opacity, resizing and hide/show.
#
# Usage: scripts/verify-x11.sh [openbox|kwin|mutter|xfwm4|i3|none] [display-number 50-69]
#   openbox, i3 and none run picom (xrender, shadows on, so the "no shadow"
#   check means something) as the compositing manager;
#   xfwm4 and mutter use their own; KWin's compositor cannot start without
#   a GPU in a container, so KWin runs uncomposited (shaped fallback).
# Needs: Xvfb, xdotool, xprop, xwininfo, wmctrl, ImageMagick, picom, the WM.
# Build first: cargo build -p horalux-platform --examples
set -u
WM=${1:-openbox}
DNUM=${2:-51}
. "$(dirname "$0")/platform/common.sh"
OUT=${OUT:-$(mktemp -d /tmp/hx-plat-x11-$WM-XXXX)}
mkdir -p "$OUT"
export DISPLAY=:$DNUM
unset WAYLAND_DISPLAY
SW=1280 SH=720

echo "== X11 verification: WM=$WM DISPLAY=$DISPLAY out=$OUT"
[ -e "/tmp/.X$DNUM-lock" ] && { echo "display :$DNUM is taken"; exit 2; }
bg Xvfb ":$DNUM" -screen 0 ${SW}x${SH}x24 +extension COMPOSITE -nolisten tcp -noreset 2>"$OUT/xvfb.log"
for _ in $(seq 1 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
"$EX/x11_probe" root-bg $BG

COMPOSITOR=""
start_picom() { picom --backend xrender --shadow --no-fading-openclose >>"$OUT/picom.log" 2>&1 & COMPOSITOR=$!; PIDS+=("$!"); }
case $WM in
    openbox) bg openbox --sm-disable; sleep 1; start_picom ;;
    kwin) bg dbus-run-session -- env QT_QPA_PLATFORM=xcb kwin_x11 --replace ;;
    mutter) bg dbus-run-session -- mutter --x11 --replace --sm-disable ;;
    # A private config: xfwm4 keeps use_compositing in xfconf, and a value
    # saved by an earlier session would silently turn compositing off.
    xfwm4) bg env XDG_CONFIG_HOME="$OUT/config" dbus-run-session -- xfwm4 --compositor=on --sm-client-disable ;;
    i3)
        printf '# i3 config file (v4)\nfont pango:monospace 8\nfor_window [class="click-logger"] floating enable\nfor_window [class="logger-b"] floating enable\nfor_window [class="logger-c"] floating enable\n' >"$OUT/i3.conf"
        bg i3 -c "$OUT/i3.conf"; sleep 1; start_picom ;;
    none) start_picom ;;
    *) echo "unknown WM $WM"; exit 2 ;;
esac >"$OUT/wm.log" 2>&1
for _ in $(seq 1 60); do
    "$EX/overlay_demo" --env >"$OUT/env.txt" 2>/dev/null
    if [ "$WM" = none ] || grep -q 'X11 WM: *[^ -]' "$OUT/env.txt"; then
        grep -q "X11 compositing: *yes" "$OUT/env.txt" && break # KWin may start compositing late
    fi
    sleep 0.5
done
sleep 1
sed 's/^/   /' "$OUT/env.txt"
COMPOSITED=no
grep -q 'X11 compositing: *yes' "$OUT/env.txt" && COMPOSITED=yes
check "detect: x11 backend, input shapes, ARGB visual" bash -c \
    "grep -q 'backend: *x11' '$OUT/env.txt' && grep -q 'X11 input shape: *yes' '$OUT/env.txt' && grep -q 'X11 ARGB visual: *yes' '$OUT/env.txt'"
[ "$WM" != none ] && check "detect: window manager named" grep -q 'X11 WM: *[^ -]' "$OUT/env.txt"
echo "   compositing: $COMPOSITED"

demo() { # log args... ; sets DEMO
    RUST_LOG=${RUST_LOG:-info,horalux_platform=debug} "$EX/overlay_demo" "${@:2}" >"$OUT/$1.log" 2>"$OUT/$1.err" &
    DEMO=$!; PIDS+=("$DEMO")
    wait_for "$OUT/$1.log" "EVENT ready" 10
}
stop_demo() { kill "$DEMO" 2>/dev/null; wait "$DEMO" 2>/dev/null; sleep 0.3; }
shot() { import -window root "$OUT/$1.png" 2>/dev/null; }
overlay_ids() { "$EX/x11_probe" overlay; }
clicks() { grep -c '^CLICK' "$1" 2>/dev/null || true; }

# Translucent fill: blended when composited, cut away (background) when shaped.
check_fill() { # png x y underlying-colour label
    local want how got
    if [ "$COMPOSITED" = yes ]; then want=$(blend40 "$4") how=blended; else want=$4 how="cut away (shaped)"; fi
    got=$(pixel "$1" "$2" "$3")
    check "$5: translucent fill is $how ($got ~ $want)" near "$got" "$want" 4
}

# ------------------------------------------------------------ placement
W=240 H=80
for a in $ANCHORS; do
    demo "anchor-$a" --anchor "$a" --offset 30,20 --seconds 3 || { ko "$a: overlay did not start"; continue; }
    sleep 0.8
    shot "anchor-$a"
    read -r x y <<<"$(expected_pos "$a" 30 20 $W $H $SW $SH)"
    expect "anchor $a +30+20: frame rectangle" "$(bbox "$OUT/anchor-$a.png" 00c000)" "${W}x${H}+$x+$y"
    if [ "$a" = center ]; then
        # Reference: the background just outside the frame (WMs may paint their own).
        ref=$(pixel "$OUT/anchor-$a.png" $((x - 12)) $((y + 40)))
        check "center: red block opaque" near "$(pixel "$OUT/anchor-$a.png" $((x + 120)) $((y + 40)))" e01010 2
        check "center: hole shows the background" near "$(pixel "$OUT/anchor-$a.png" $((x + 20)) $((y + 40)))" \
            "$(pixel "$OUT/anchor-$a.png" $((x - 3)) $((y + 40)))" 3
        check_fill "$OUT/anchor-$a.png" $((x + 200)) $((y + 40)) "$(pixel "$OUT/anchor-$a.png" $((x + 280)) $((y + 40)))" "center"
        check "no shadow around the overlay" near "$(pixel "$OUT/anchor-$a.png" $((x - 3)) $((y + 40)))" "$ref" 4
    fi
    stop_demo
done

# ------------------------------------------- placement by insets (shadows)
insets_checks
demo insets-crop --anchor top-right --offset 0,0 --insets 30 --seconds 4 || ko "overlay did not start"
sleep 0.8
wid=$("$EX/x11_probe" overlay | head -1)
geom=$(xwininfo -id "$wid" 2>/dev/null | awk '/Absolute upper-left X/ {x=$NF} /Absolute upper-left Y/ {y=$NF}
    /^ *Width/ {w=$NF} /^ *Height/ {h=$NF} END {print w "x" h "+" x "+" y}')
expect "offset 0: window cropped to the monitor (shadow cut at the edge)" "$geom" "270x110+$((SW - 270))+0"
stop_demo

# ------------------------------------------- properties, stacking, clicks
bg "$EX/x11_click_logger" 300 180 680 360 336699 >"$OUT/logger-a.log"
LOGGER_A=$!
wait_for "$OUT/logger-a.log" MAPPED 5
sleep 0.8
demo main --anchor center --offset 0,0 --size 400x200 --seconds 120 || ko "overlay did not start"
sleep 1
WID=$(overlay_ids | head -1)
echo "   overlay window: $WID"
xwininfo -id "$WID" >"$OUT/xwininfo.txt" 2>&1
xprop -id "$WID" >"$OUT/xprop.txt" 2>&1
check "override-redirect, depth 32" bash -c \
    "grep -q 'Override Redirect State: yes' '$OUT/xwininfo.txt' && grep -q 'Depth: 32' '$OUT/xwininfo.txt'"
check "empty input shape (click-through)" bash -c "'$EX/x11_probe' shape $WID | grep -q '^input=0 '"
if [ "$WM" = mutter ]; then
    # Mutter rewrites _NET_WM_STATE of override-redirect windows it tracks.
    echo "   $(grep '_NET_WM_STATE(ATOM)' "$OUT/xprop.txt")"
else
    check "_NET_WM_STATE above, sticky, skip taskbar/pager/switcher" bash -c \
        "grep -q '_NET_WM_STATE(ATOM) = _NET_WM_STATE_ABOVE, _NET_WM_STATE_STICKY, _NET_WM_STATE_SKIP_TASKBAR, _NET_WM_STATE_SKIP_PAGER, _KDE_NET_WM_STATE_SKIP_SWITCHER' '$OUT/xprop.txt'"
fi
check "WM_HINTS input = False, _COMPTON_SHADOW = 0, OSD window type" bash -c \
    "grep -q 'input focus: False' '$OUT/xprop.txt' && grep -q '_COMPTON_SHADOW(CARDINAL) = 0' '$OUT/xprop.txt' && grep -q '_KDE_NET_WM_WINDOW_TYPE_ON_SCREEN_DISPLAY' '$OUT/xprop.txt'"
# Overlay 400x200 centred: x 440..839, y 260..459; red block at 640,360.
shot main-a
check "overlay above the existing window (red block visible)" near "$(pixel "$OUT/main-a.png" 640 360)" e01010 2
check_fill "$OUT/main-a.png" 800 300 336699 "over a window"

# A new window mapped on top of the overlay: we must come back on top.
bg "$EX/x11_click_logger" 380 220 520 280 996633 logger-b >"$OUT/logger-b.log"
LOGGER_B=$!
wait_for "$OUT/logger-b.log" MAPPED 5
sleep 1.2
shot main-b
check "restacked above a newly mapped window" near "$(pixel "$OUT/main-b.png" 640 360)" e01010 2
# Click-through: points on the red block, the border, the fill and the hole.
b=$(clicks "$OUT/logger-b.log")
for p in "640 360" "441 300" "800 300" "460 360"; do xdotool mousemove $p click 1; sleep 0.3; done
sleep 0.5
a=$(clicks "$OUT/logger-b.log")
expect "click-through: clicks on the overlay reach the window underneath" $((a - b)) 4
# Control: logger-b (an ordinary window) does block clicks to logger-a.
ba=$(clicks "$OUT/logger-a.log"); bb=$(clicks "$OUT/logger-b.log")
xdotool mousemove 870 470 click 1; sleep 0.5
expect "control: an ordinary window above takes the click (window above / below)" \
    "$(($(clicks "$OUT/logger-b.log") - bb))/$(($(clicks "$OUT/logger-a.log") - ba))" 1/0

xdotool search --name '^click-logger$' windowactivate --sync 2>/dev/null || wmctrl -a click-logger 2>/dev/null
xdotool search --name '^click-logger$' windowraise 2>/dev/null
sleep 1.2
shot main-c
check "still on top after raising the other window" near "$(pixel "$OUT/main-c.png" 640 360)" e01010 2
"$EX/x11_probe" stack >"$OUT/stack.txt"
check "overlay is the topmost viewable window" bash -c "grep 'viewable=yes' '$OUT/stack.txt' | head -1 | grep -q 'Horalux clock'"
echo "   restacks so far: $(grep -c 'restack ' "$OUT/main.err")"
# Later checks expect logger-b on top again.
xdotool search --name '^logger-b$' windowactivate --sync 2>/dev/null || wmctrl -a logger-b 2>/dev/null
xdotool search --name '^logger-b$' windowraise 2>/dev/null
sleep 1

# Workspaces: override-redirect windows are on every workspace.
if [ "$(wmctrl -d 2>/dev/null | wc -l)" -gt 1 ]; then
    wmctrl -s 1; sleep 1
    shot workspace
    check "visible on another workspace" near "$(pixel "$OUT/workspace.png" 640 360)" e01010 2
    wmctrl -s 0; sleep 0.5
else
    skip "workspace switch (single workspace)"
fi

# ------------------------------------------------------- over_fullscreen
wmctrl -r logger-b -b add,fullscreen 2>/dev/null; sleep 1.5
shot fs-over
if xwininfo -name logger-b 2>/dev/null | grep -q "Width: $SW"; then
    check "over_fullscreen = true: above a full-screen window" near "$(pixel "$OUT/fs-over.png" 640 360)" e01010 2
    stop_demo
    demo under --anchor center --offset 0,0 --size 400x200 --seconds 60 --over-fullscreen false || ko "overlay did not start"
    sleep 1.5
    shot fs-under
    "$EX/x11_probe" stack >"$OUT/stack-under.txt"
    check "over_fullscreen = false: hidden under the full-screen window" near "$(pixel "$OUT/fs-under.png" 640 360)" 996633 2
    check "  ... by staying unmapped while covered" bash -c "grep 'Horalux clock' '$OUT/stack-under.txt' | grep -q 'viewable=no'"
    wmctrl -r logger-b -b remove,fullscreen; sleep 1.5
    shot fs-left
    check "over_fullscreen = false: back on top when it leaves full-screen" near "$(pixel "$OUT/fs-left.png" 640 360)" e01010 2
    check "  ... and mapped again by an event when it left full-screen" grep -q 'restack .*Show' "$OUT/under.err"
    stop_demo
    wmctrl -r logger-b -b add,fullscreen; sleep 1.5
    demo fs-flip --anchor center --offset 0,0 --size 400x200 --seconds 30 --flip-after 3 || ko "overlay did not start"
    sleep 1.5; shot fs-flip-before
    wait_for "$OUT/fs-flip.log" "EVENT flipped" 5; sleep 1; shot fs-flip-after
    check "live over_fullscreen true -> false: hidden at once" bash -c \
        "near \$(pixel '$OUT/fs-flip-before.png' 640 360) e01010 2 && near \$(pixel '$OUT/fs-flip-after.png' 640 360) 996633 2"
    wmctrl -r logger-b -b remove,fullscreen; sleep 1
else
    skip "over_fullscreen (the WM did not make the window full-screen)"
fi
stop_demo

# ------------------------------------------------- compositor stop/start
if [ -n "$COMPOSITOR" ]; then
    demo comp --anchor center --offset 0,0 --size 400x200 --seconds 60 || ko "overlay did not start"
    sleep 0.5
    kill "$COMPOSITOR"; sleep 1.5
    shot comp-off
    check "compositor stopped: event delivered" grep -q 'EVENT compositing active=false' "$OUT/comp.log"
    check "  ... shaped fallback: fill cut away" near "$(pixel "$OUT/comp-off.png" 800 300)" 996633 2
    check "  ... shaped fallback: red block opaque" near "$(pixel "$OUT/comp-off.png" 640 360)" e01010 2
    check "  ... no input region came back" bash -c "'$EX/x11_probe' shape \$('$EX/x11_probe' overlay | head -1) | grep -q '^input=0 '"
    b=$(clicks "$OUT/logger-b.log"); xdotool mousemove 640 360 click 1; sleep 0.5
    expect "  ... still click-through when shaped" $(($(clicks "$OUT/logger-b.log") - b)) 1
    start_picom; sleep 2
    shot comp-on
    check "compositor started: event delivered" grep -q 'EVENT compositing active=true' "$OUT/comp.log"
    check "  ... translucent again" near "$(pixel "$OUT/comp-on.png" 800 300)" "$(blend40 996633)" 4
    stop_demo
else
    skip "compositor stop/start (no separate compositing manager)"
fi

# ---------------------------------------------- opacity, resize, hide/show
demo opacity --anchor center --offset 0,0 --size 400x200 --seconds 30 --opacity 0.5 || ko "overlay did not start"
sleep 0.8
shot opacity
if [ "$COMPOSITED" = yes ]; then
    # 50 % of e01010 over 996633 (premultiplied blend).
    check "opacity 0.5 halves the red block" near "$(pixel "$OUT/opacity.png" 640 360)" bd3b22 6
else
    check "opacity 0.5 without compositor: shown (all-or-nothing)" near "$(pixel "$OUT/opacity.png" 640 360)" e01010 2
fi
stop_demo
demo grow --anchor top-right --offset 30,20 --tick --grow --seconds 30 || ko "overlay did not start"
nth_ready() { # n: wait until the n-th presentation, then let the compositor paint
    for _ in $(seq 1 50); do [ "$(grep -c 'EVENT ready' "$OUT/grow.log")" -ge "$1" ] && break; sleep 0.1; done
    sleep 0.4
}
nth_ready 2
shot grow
read -r x y <<<"$(expected_pos top-right 30 20 320 80 $SW $SH)"
expect "resized frame (320 wide) re-anchored top-right" "$(bbox "$OUT/grow.png" 00c000)" "320x80+$x+$y"
nth_ready 3
shot grow2
read -r x y <<<"$(expected_pos top-right 30 20 240 80 $SW $SH)"
expect "  ... and back to 240 wide" "$(bbox "$OUT/grow2.png" 00c000)" "240x80+$x+$y"
stop_demo
demo hide --anchor center --offset 0,0 --hide-after 1 --seconds 30 || ko "overlay did not start"
sleep 1.6
check "hide destroys the window" bash -c "[ -z \"\$('$EX/x11_probe' overlay)\" ]"
sleep 2.2
check "present after hide shows it again" bash -c "[ -n \"\$('$EX/x11_probe' overlay)\" ]"
stop_demo

# ---------------------------------------------------------- desktop layer
# The clock 400x200 at the centre (440..839 x 260..459) and a window over its
# right half (640..999). With a stacking WM, a desktop-type window (like a
# file manager's desktop icons) lies under everything and takes the clicks
# that pass through the clock; tiling WMs and no WM have only the root.
kill "$LOGGER_A" "$LOGGER_B" 2>/dev/null
sleep 0.5
DESK_LOG=
case $WM in
    i3 | none) ;;
    *)
        bg "$EX/x11_click_logger" 0 0 "$SW" "$SH" "$BG" desktop desk-logger >"$OUT/desklogger.log"
        DESK_LOG=$OUT/desklogger.log
        wait_for "$DESK_LOG" MAPPED 5
        ;;
esac
bg "$EX/x11_click_logger" 640 200 360 320 996633 logger-c >"$OUT/logger-c.log"
LOGGER_C=$!
wait_for "$OUT/logger-c.log" MAPPED 5
sleep 1
demo desk --layer desktop --anchor center --offset 0,0 --size 400x200 --seconds 60 --layer-after 12 ||
    ko "overlay did not start"
sleep 1.5; shot desk
check "desktop layer: visible over the desktop" near "$(pixel "$OUT/desk.png" 620 360)" e01010 2
check "desktop layer: an ordinary window over it covers it" near "$(pixel "$OUT/desk.png" 660 360)" 996633 2
WID=$("$EX/x11_probe" overlay | head -1)
xprop -id "$WID" >"$OUT/desk-xprop.txt" 2>&1
xwininfo -id "$WID" >"$OUT/desk-xwininfo.txt" 2>&1
case $WM in
    i3 | none) check "desktop layer: override-redirect, kept at the bottom" grep -q 'Override Redirect State: yes' "$OUT/desk-xwininfo.txt" ;;
    mutter) check "desktop layer: managed desktop-type window (GNOME)" bash -c \
        "grep -q 'Override Redirect State: no' '$OUT/desk-xwininfo.txt' && grep -q '_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_DESKTOP' '$OUT/desk-xprop.txt'" ;;
    # Window managers rewrite _NET_WM_STATE with the states they track
    # (Openbox keeps "sticky" as _NET_WM_DESKTOP = all instead).
    *) check "desktop layer: managed window, BELOW, sticky, skip taskbar and pager" bash -c \
        "grep -q 'Override Redirect State: no' '$OUT/desk-xwininfo.txt' && grep '_NET_WM_STATE(ATOM)' '$OUT/desk-xprop.txt' | grep -q _NET_WM_STATE_BELOW &&
         grep '_NET_WM_STATE(ATOM)' '$OUT/desk-xprop.txt' | grep -q SKIP_TASKBAR && grep '_NET_WM_STATE(ATOM)' '$OUT/desk-xprop.txt' | grep -q SKIP_PAGER &&
         { grep '_NET_WM_STATE(ATOM)' '$OUT/desk-xprop.txt' | grep -q STICKY || grep -q '_NET_WM_DESKTOP(CARDINAL) = 4294967295' '$OUT/desk-xprop.txt'; }" ;;
esac
check "desktop layer: never focused, empty input shape" bash -c \
    "grep -q 'input focus: False' '$OUT/desk-xprop.txt' && '$EX/x11_probe' shape $WID | grep -q '^input=0 '"
if [ -n "$DESK_LOG" ]; then
    bd=$(clicks "$DESK_LOG"); bc=$(clicks "$OUT/logger-c.log")
    xdotool mousemove 620 360 click 1; sleep 0.3; xdotool mousemove 460 360 click 1; sleep 0.5
    expect "desktop layer: clicks on the clock reach the desktop beneath (desktop / window)" \
        "$(($(clicks "$DESK_LOG") - bd))/$(($(clicks "$OUT/logger-c.log") - bc))" 2/0
fi
# Activating and lowering other windows does not bring the clock up. (No
# --sync: Mutter may refuse the activation, and the wait would outlast the
# demo's layer switch.)
xdotool search --name '^logger-c$' windowactivate 2>/dev/null
sleep 0.5
for id in $(xdotool search --name '^logger-c$' 2>/dev/null); do "$EX/x11_probe" lower "$id"; done
sleep 1; shot desk-lowered
if grep -q "EVENT switched" "$OUT/desk.log"; then
    ko "desktop layer: stays under a window that is lowered or activated (too slow: the clock had already switched)"
else
    check "desktop layer: stays under a window that is lowered or activated" near "$(pixel "$OUT/desk-lowered.png" 660 360)" 996633 2
fi
if [ "$WM" = kwin ]; then
    wmctrl -k on 2>/dev/null; sleep 1.5; shot desk-showdesktop
    for id in $(xprop -root _NET_CLIENT_LIST_STACKING | sed 's/.*# //; s/,//g'); do
        xprop -id "$id" WM_NAME | sed 's/.*= //'
    done >"$OUT/desk-showdesktop-stack.txt" # bottom first
    echo "   KWin \"Show Desktop\" stacking, bottom first: $(tr '\n' ' ' <"$OUT/desk-showdesktop-stack.txt")"
    echo "   KWin \"Show Desktop\": clock pixel $(pixel "$OUT/desk-showdesktop.png" 620 360) (e01010 = still shown), window $(xwininfo -id "$WID" | sed -n 's/.*Map State: //p')"
    wmctrl -k off 2>/dev/null; sleep 1
fi
wait_for "$OUT/desk.log" "EVENT switched" 15; sleep 1; shot desk-above
check "live desktop -> above: on top of the window at once" bash -c \
    "near \$(pixel '$OUT/desk-above.png' 660 360) e01010 2 && near \$(pixel '$OUT/desk-above.png' 620 360) e01010 2"
stop_demo
demo desk2 --anchor center --offset 0,0 --size 400x200 --seconds 60 --layer-after 3 || ko "overlay did not start"
sleep 1.5; shot desk2-before
wait_for "$OUT/desk2.log" "EVENT switched" 10; sleep 1.5; shot desk2-after
check "live above -> desktop: under the window at once, still on the desktop" bash -c \
    "near \$(pixel '$OUT/desk2-before.png' 660 360) e01010 2 && near \$(pixel '$OUT/desk2-after.png' 660 360) 996633 2 && near \$(pixel '$OUT/desk2-after.png' 620 360) e01010 2"
if [ -n "$COMPOSITOR" ]; then
    kill "$COMPOSITOR"; sleep 1.5; shot desk-shaped
    check "desktop layer without a compositor: shaped, still under the window" bash -c \
        "near \$(pixel '$OUT/desk-shaped.png' 620 360) e01010 2 && near \$(pixel '$OUT/desk-shaped.png' 660 360) 996633 2 && near \$(pixel '$OUT/desk-shaped.png' 460 360) $BG 2"
    start_picom; sleep 1.5
fi
stop_demo
kill "$LOGGER_C" 2>/dev/null

# ------------------------------------------------ RandR monitors, Xft.dpi
geoms() { # "WxH+X+Y" of every overlay window, sorted
    for id in $("$EX/x11_probe" overlay); do
        xwininfo -id "$id" 2>/dev/null | awk '/Absolute upper-left X/ {x=$NF} /Absolute upper-left Y/ {y=$NF}
            /^ *Width/ {w=$NF} /^ *Height/ {h=$NF} END {print w "x" h "+" x "+" y}'
    done | sort | tr '\n' ' ' | sed 's/ $//'
}
if xrandr --setmonitor HX-LEFT 640/169x720/190+0+0 none 2>/dev/null &&
    xrandr --setmonitor HX-RIGHT 640/169x720/190+640+0 none 2>/dev/null; then
    sleep 1
    demo mm --output all --anchor top-left --offset 30,20 --seconds 30 || ko "overlay did not start"
    sleep 1
    check "output = all: one window per RandR monitor" bash -c \
        "l=\$(grep 'EVENT ready' '$OUT/mm.log' | tail -1); for n in HX-LEFT HX-RIGHT screen; do grep -q \"\\\"\$n\\\"\" <<<\"\$l\" || exit 1; done"
    expect "  ... each placed on its monitor" "$(geoms)" "240x80+30+20 240x80+30+20 240x80+670+20"
    stop_demo
    demo mm2 --output HX-RIGHT --anchor top-right --offset 30,20 --seconds 30 || ko "overlay did not start"
    sleep 1
    expect "output = HX-RIGHT, top-right" "$(geoms)" "240x80+1010+20"
    echo "Xft.dpi: 144" | xrdb -merge
    sleep 1.5
    check "Xft.dpi 144: scale-changed event, rendered at 1.5" bash -c \
        "grep -q 'EVENT scale-changed' '$OUT/mm2.log' && grep -q 'EVENT render scale=1.500' '$OUT/mm2.log'"
    expect "  ... 360x120 frame, offset scaled to 45,30" "$(geoms)" "360x120+875+30"
    xrandr --delmonitor HX-RIGHT; sleep 1.5
    # The fallback is RandR's primary monitor (some WMs set one), else the first.
    prim=$(awk '/EVENT output/ && /primary=true/ {print $3; exit}' "$OUT/mm2.log")
    [ -z "$prim" ] && prim=$(awk '/EVENT output/ {print $3; exit}' "$OUT/mm2.log")
    check "monitor removed: its window closed (event), clock moves to the primary ($prim)" bash -c \
        "grep -q 'EVENT surface-closed Some(\"HX-RIGHT\")' '$OUT/mm2.log' && grep 'EVENT ready' '$OUT/mm2.log' | tail -1 | grep -q 'showing=\[\"$prim\"\]'"
    stop_demo
    xrandr --delmonitor HX-LEFT 2>/dev/null
    echo "Xft.dpi: 96" | xrdb -merge
else
    skip "RandR monitors (xrandr --setmonitor unsupported)"
fi

summary "X11 $WM"
