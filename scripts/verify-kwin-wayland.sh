#!/usr/bin/env bash
# Verify the layer-shell backend on KWin Wayland (Plasma's compositor).
#
# 1. KWin --virtual: protocol level (WAYLAND_DEBUG): detection, globals,
#    layer, empty input region, KDE output order (primary), fractional
#    scale 1.5 (KWin's --scale) with a 1:1 buffer through the viewport.
# 2. KWin nested in an Xvfb window (its windowed X11 backend): placement of
#    all 9 anchors in screenshots, transparency, click-through with real
#    pointer input (xdotool clicks into KWin's window become wl_pointer
#    events) and a control, full-screen windows vs the overlay and top layers,
#    and position.layer = desktop (bottom layer: over a background-layer
#    "desktop", under a window, live switches both ways).
#
# KWin's virtual backend has no input devices and ordinary clients may not use
# fake-input, hence the nested session for clicks (method from Sonolux).
#
# Usage: [KWIN=/path/to/kwin_wayland] scripts/verify-kwin-wayland.sh [display-number 50-69, default 57]
# Needs: kwin_wayland (Plasma 5.27+), Xvfb, xdotool, xwininfo, ImageMagick,
#        dbus-run-session.
# Build first: cargo build -p horalux-platform --examples
set -u
DNUM=${1:-57}
. "$(dirname "$0")/platform/common.sh"
OUT=${OUT:-$(mktemp -d /tmp/hx-plat-kwin-XXXX)}
mkdir -p "$OUT"
SW=1280 SH=720
export XDG_RUNTIME_DIR="$OUT/run"
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
unset DISPLAY WAYLAND_DISPLAY
# kwin_wayland usually has a file capability (cap_sys_resource) that a
# container refuses to exec; a plain copy runs without it.
# KWIN=/path/to/kwin_wayland (or a wrapper) tests another KWin build.
KWIN=${KWIN:-$(command -v kwin_wayland)}
if ! "$KWIN" --help >/dev/null 2>&1; then
    mkdir -p "$OUT/bin" && cp "$KWIN" "$OUT/bin/kwin_wayland" && KWIN="$OUT/bin/kwin_wayland"
fi
kill_kwin() { pkill -f "kwin_wayland .*--socket $1" 2>/dev/null; sleep 1; }
# dbus-run-session does not always take KWin down with it.
trap 'cleanup; pkill -f "kwin_wayland .*--socket wayland-hx-plat-kwin" 2>/dev/null' EXIT

demo() { # log args... ; sets DEMO
    WAYLAND_DEBUG=${WDEBUG:-0} RUST_LOG=info,horalux_platform=debug env -u DISPLAY "$EX/overlay_demo" "${@:2}" \
        >"$OUT/$1.log" 2>"$OUT/$1.err" &
    DEMO=$!; PIDS+=("$DEMO")
    wait_for "$OUT/$1.log" "EVENT ready" 15
}
stop_demo() { kill "$DEMO" 2>/dev/null; wait "$DEMO" 2>/dev/null; sleep 0.3; }

# ------------------------------------------------------ 1. virtual KWin
SOCK=wayland-hx-plat-kwinv
dbus-run-session -- "$KWIN" --virtual --no-lockscreen --width $SW --height $SH --scale 1.5 --socket $SOCK >"$OUT/kwin-virtual.log" 2>&1 &
PIDS+=("$!")
for _ in $(seq 1 150); do [ -e "$XDG_RUNTIME_DIR/$SOCK" ] && break; sleep 0.1; done
sleep 2
export WAYLAND_DISPLAY=$SOCK
echo "== KWin Wayland verification: virtual $SOCK, then nested on :$DNUM; out=$OUT"
"$EX/overlay_demo" --env >"$OUT/env.txt" 2>&1
sed 's/^/   /' "$OUT/env.txt"
check "detect: kwin_wayland, layer-shell, fractional scale, viewporter" bash -c \
    "grep -q 'compositor: *kwin_wayland' '$OUT/env.txt' && grep -q 'backend: *layer-shell' '$OUT/env.txt' && grep -q 'fractional scale: *yes' '$OUT/env.txt' && grep -q 'viewporter: *yes' '$OUT/env.txt'"
check "KDE output order offered" grep -q 'KDE output order: *yes' "$OUT/env.txt"
WDEBUG=1 demo virtual --anchor top-right --offset 30,20 --seconds 4 --blur
sleep 3
E="$OUT/virtual.err"
# KWin 6 (layer-shell 4+) gets the `dock` namespace so Show Desktop leaves the
# clock alone; KWin 5.27 (layer-shell 3) stacks typed surfaces by type, so
# the clock keeps its own name there.
if grep -qE 'global, \([0-9]+, Some\("zwlr_layer_shell_v1"\), [0-3]\)' "$E"; then NS=horalux; else NS=dock; fi
echo "   (layer-shell namespace expected on this KWin: $NS)"
check "primary output from kde_output_order_v1" grep -q 'EVENT output Virtual-0 .* primary=true' "$OUT/virtual.log"
check "overlay layer (3), empty input region, no keyboard, exclusive zone 0" bash -c \
    "grep -qE 'get_layer_surface\(.*, 3, (Some\()?\"$NS\"\)' '$E' && grep -q 'set_input_region(wl_region' '$E' && ! grep -q 'wl_region@[0-9]*\.add' '$E' && grep -q 'set_keyboard_interactivity(0)' '$E' && grep -q 'set_exclusive_zone(0)' '$E'"
if grep -q 'EVENT output .* scale=1.500' "$OUT/virtual.log"; then
    check "fractional scale 1.5 from KWin" grep -qE 'preferred_scale(, )?\(180\)' "$E"
    check "rendered at 1.5: 360x120 buffer, viewport 240x80" bash -c \
        "grep -q 'EVENT render scale=1.500' '$OUT/virtual.log' && grep -qE 'create_buffer\((new id )?wl_buffer@[0-9]*, 0, 360, 120, 1440, 0\)' '$E' && grep -q 'set_destination(240, 80)' '$E'"
else
    skip "fractional scale: this KWin did not apply --scale 1.5 to its output (KWin 6 keeps output scales in its own configuration)"
fi
check "configure acked, no frame callbacks" bash -c \
    "grep -q 'ack_configure' '$E' && ! grep -q 'wl_surface@[0-9]*\.frame(' '$E'"
if grep -q 'KDE blur: *yes' "$OUT/env.txt"; then
    check "blur region sent (org_kde_kwin_blur)" grep -q 'org_kde_kwin_blur@[0-9]*\.set_region' "$E"
else
    skip "KDE blur: KWin only offers org_kde_kwin_blur with its OpenGL blur effect (no GPU here)"
fi
stop_demo
WDEBUG=1 demo virtual-top --over-fullscreen false --seconds 2
check "over_fullscreen = false: top layer (2)" grep -qE "get_layer_surface\\(.*, 2, (Some\\()?\"$NS\"\\)" "$OUT/virtual-top.err"
stop_demo
kill_kwin $SOCK

# ------------------------------------------------------- 2. nested KWin
export DISPLAY=:$DNUM
[ -e "/tmp/.X$DNUM-lock" ] && { echo "display :$DNUM is taken"; exit 2; }
bg Xvfb ":$DNUM" -screen 0 4000x1200x24 -nolisten tcp -noreset 2>"$OUT/xvfb.log"
for _ in $(seq 1 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
SOCK=wayland-hx-plat-kwinn
# The session bus address is kept so the desktop-layer section can ask
# KWin for "Show Desktop".
dbus-run-session -- sh -c 'echo "$DBUS_SESSION_BUS_ADDRESS" >"$0/bus"; exec "$@"' "$OUT" \
    "$KWIN" --x11-display ":$DNUM" --no-lockscreen --width $SW --height $SH --socket $SOCK >"$OUT/kwin-nested.log" 2>&1 &
PIDS+=("$!")
for _ in $(seq 1 200); do [ -e "$XDG_RUNTIME_DIR/$SOCK" ] && break; sleep 0.1; done
sleep 2
WID=$(xwininfo -root -tree | grep -i '"KDE Wayland Compositor' | awk '{print $1}' | head -1)
[ -n "$WID" ] || { ko "KWin's nested window not found"; summary "KWin Wayland"; exit 1; }
export WAYLAND_DISPLAY=$SOCK
shot() { import -window "$WID" "$OUT/$1.png" 2>/dev/null; }
clicks() { grep -c '^CLICK' "$1" 2>/dev/null || true; }
click() { # move away first so each click comes with fresh pointer motion
    xdotool mousemove --window "$WID" 3 3 sleep 0.2 mousemove --window "$WID" "$1" "$2" sleep 0.3 click 1
    sleep 0.6
    xdotool mousemove --window "$WID" $((SW - 2)) $((SH - 2))
}

W=240 H=80
for a in $ANCHORS; do
    demo "anchor-$a" --anchor "$a" --offset 30,20 --seconds 4 || { ko "$a: overlay did not start"; continue; }
    sleep 1.2
    shot "anchor-$a"
    read -r x y <<<"$(expected_pos "$a" 30 20 $W $H $SW $SH)"
    expect "anchor $a +30+20: frame rectangle" "$(bbox "$OUT/anchor-$a.png" 00c000)" "${W}x${H}+$x+$y"
    if [ "$a" = center ]; then
        ref=$(pixel "$OUT/anchor-$a.png" $((x - 12)) $((y + 40)))
        check "center: red block opaque" near "$(pixel "$OUT/anchor-$a.png" $((x + 120)) $((y + 40)))" e01010 2
        check "center: hole shows what is behind" near "$(pixel "$OUT/anchor-$a.png" $((x + 20)) $((y + 40)))" "$ref" 3
        check "center: translucent fill blended" near "$(pixel "$OUT/anchor-$a.png" $((x + 200)) $((y + 40)))" "$(blend40 "$ref")" 4
    fi
    stop_demo
done

# Placement by insets (shadows), and no negative margins.
WDEBUG=1 insets_checks
check "offset 0: shadow cropped at the output edge (270x110 surface, margins 0)" bash -c \
    "grep -q 'set_size(270, 110)' '$OUT/insets-top-right-0.err' && ! grep -q 'set_margin(.*-' '$OUT/insets-top-right-0.err'"

env -u DISPLAY "$EX/wl_click_logger" 336699 ${SW}x${SH} >"$OUT/logger.log" 2>&1 &
PIDS+=("$!")
wait_for "$OUT/logger.log" CONFIGURED 10
sleep 2
b=$(clicks "$OUT/logger.log"); click 100 100
expect "sanity: clicks reach the test window" $(($(clicks "$OUT/logger.log") - b)) 1
demo main --anchor center --offset 0,0 --size 400x200 --seconds 120 || ko "overlay did not start"
sleep 1.5; shot main
check "overlay drawn above the window" near "$(pixel "$OUT/main.png" 640 360)" e01010 2
check "fill blended over the window" near "$(pixel "$OUT/main.png" 800 300)" "$(blend40 336699)" 4
b=$(clicks "$OUT/logger.log")
click 640 360; click 441 300; click 800 300; click 460 360
expect "click-through: clicks on the overlay reach the window underneath" $(($(clicks "$OUT/logger.log") - b)) 4
stop_demo
env -u DISPLAY "$EX/wl_click_logger" 996633 400x300 title=logger-b >"$OUT/logger-b.log" 2>&1 &
PIDS+=("$!")
wait_for "$OUT/logger-b.log" CONFIGURED 10
sleep 1.5
shot control
# Find a point inside logger-b from the screenshot (KWin places it).
read -r bx by <<<"$(convert "$OUT/control.png" -alpha off -fill '#ff00ff' -opaque '#996633' -fill black +opaque '#ff00ff' \
    -format '%@' info: | awk -F'[x+]' '{print $3 + int($1 / 2), $4 + int($2 / 2)}')"
if [ -n "${bx:-}" ] && [ "${bx:-0}" -gt 0 ]; then
    ba=$(clicks "$OUT/logger.log"); bb=$(clicks "$OUT/logger-b.log")
    click "$bx" "$by"
    expect "control: an ordinary window above takes the click (above / below)" \
        "$(($(clicks "$OUT/logger-b.log") - bb))/$(($(clicks "$OUT/logger.log") - ba))" 1/0
else
    skip "control (second window not visible)"
fi
pkill -f "wl_click_logger 996633 400x300" 2>/dev/null
sleep 0.5

# Full-screen window: the overlay layer stays above, the top layer does not.
pkill -f "wl_click_logger 336699" 2>/dev/null; sleep 0.5
env -u DISPLAY "$EX/wl_click_logger" 336699 ${SW}x${SH} fullscreen >"$OUT/logger-fs.log" 2>&1 &
LOGGER_FS=$!; PIDS+=("$!")
wait_for "$OUT/logger-fs.log" CONFIGURED 10
sleep 1.5
demo fs-over --anchor center --offset 0,0 --size 400x200 --seconds 30 || ko "overlay did not start"
sleep 1.5; shot fs-over
check "over_fullscreen = true (overlay layer): above a full-screen window" near "$(pixel "$OUT/fs-over.png" 640 360)" e01010 2
b=$(clicks "$OUT/logger-fs.log"); click 640 360
expect "  ... and click-through to it" $(($(clicks "$OUT/logger-fs.log") - b)) 1
stop_demo
demo fs-under --anchor center --offset 0,0 --size 400x200 --seconds 30 --over-fullscreen false || ko "overlay did not start"
sleep 1.5; shot fs-under
check "over_fullscreen = false (top layer): hidden under the active full-screen window" \
    near "$(pixel "$OUT/fs-under.png" 640 360)" 336699 2
stop_demo
# Live change (a settings change while shown): the layer must follow at once.
demo fs-flip --anchor center --offset 0,0 --size 400x200 --seconds 30 --flip-after 3 || ko "overlay did not start"
sleep 1.5; shot fs-flip-before
wait_for "$OUT/fs-flip.log" "EVENT flipped" 5; sleep 1; shot fs-flip-after
check "live over_fullscreen true -> false: hidden at once under the full-screen window" bash -c \
    "near \$(pixel '$OUT/fs-flip-before.png' 640 360) e01010 2 && near \$(pixel '$OUT/fs-flip-after.png' 640 360) 336699 2"
stop_demo
demo fs-flip2 --anchor center --offset 0,0 --size 400x200 --seconds 30 --over-fullscreen false --flip-after 3 || ko "overlay did not start"
sleep 1.5; shot fs-flip2-before
wait_for "$OUT/fs-flip2.log" "EVENT flipped" 5; sleep 1; shot fs-flip2-after
check "live over_fullscreen false -> true: back above the full-screen window at once" bash -c \
    "near \$(pixel '$OUT/fs-flip2-before.png' 640 360) 336699 2 && near \$(pixel '$OUT/fs-flip2-after.png' 640 360) e01010 2"
stop_demo
kill "$LOGGER_FS" 2>/dev/null

# toggle_show_desktop: what Meta+D does, run as a KWin script. (KWin's D-Bus
# showDesktop(true) only lasts while the calling client stays on the bus, so
# a one-shot dbus-send would undo itself at once.)
toggle_show_desktop() {
    local js="$OUT/show-desktop.js" name id
    [ -s "$OUT/bus" ] || return 1
    name="hx-show-desktop-$RANDOM"
    echo 'workspace.slotToggleShowDesktop();' >"$js"
    id=$(DBUS_SESSION_BUS_ADDRESS=$(cat "$OUT/bus") dbus-send --session --print-reply --dest=org.kde.KWin \
        /Scripting org.kde.kwin.Scripting.loadScript string:"$js" string:"$name" 2>/dev/null | awk '/int32/ {print $2}')
    [ -n "$id" ] || return 1
    # The script's object is /Scripting/Script<id> on KWin 6 and /<id> on KWin 5.
    DBUS_SESSION_BUS_ADDRESS=$(cat "$OUT/bus") dbus-send --session --print-reply --dest=org.kde.KWin \
        "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null 2>&1 ||
        DBUS_SESSION_BUS_ADDRESS=$(cat "$OUT/bus") dbus-send --session --print-reply --dest=org.kde.KWin \
            "/$id" org.kde.kwin.Script.run >/dev/null 2>&1 || return 1
    sleep 0.3
    DBUS_SESSION_BUS_ADDRESS=$(cat "$OUT/bus") dbus-send --session --dest=org.kde.KWin \
        /Scripting org.kde.kwin.Scripting.unloadScript string:"$name" >/dev/null 2>&1
    return 0
}

# show_desktop_check NAME LAYER: turn KWin's "Show Desktop" on, check that the
# ordinary window is out of the way and the clock still visible where the
# window was and beside it, then turn it off again. KWin 6 hides windows for
# Show Desktop; KWin 5 raises the desktop over them instead, which covers a
# clock on the desktop layer too (as on Plasma X11), so that case is skipped.
show_desktop_check() {
    if ! toggle_show_desktop; then
        skip "$1: KWin's Show Desktop could not be scripted"
        return
    fi
    sleep 1.5; shot "$1-showdesktop"
    check "$1: Show Desktop took effect (the window is out of the way)" bash -c \
        "! near \$(pixel '$OUT/$1-showdesktop.png' $((cx0 + 20)) $((cy0 + 20))) 996633 2"
    if [ "$NS" = horalux ] && [ "$2" = desktop ]; then
        skip "$1: KWin 5 raises the desktop over the desktop layer during Show Desktop (known)"
    else
        check "$1: Show Desktop keeps the clock (where the window was, and beside it)" bash -c \
            "near \$(pixel '$OUT/$1-showdesktop.png' $IN $MY) e01010 2 && near \$(pixel '$OUT/$1-showdesktop.png' $OUTX $MY) e01010 2"
    fi
    toggle_show_desktop
    sleep 1
}

# ---------------------------------------------------------- desktop layer
# A full-output surface on the layer-shell background layer stands in for
# the wallpaper and desktop icons (namespace "desktop", like plasmashell's,
# so KWin treats it as the desktop: Show Desktop focuses it), and a 400x300 window (placed by KWin)
# overlaps the clock's left half: the clock (400x200) is put so its left
# half lies inside the window and its right half over the desktop.
bg env -u DISPLAY "$EX/wl_click_logger" "$BG" background title=desktop >"$OUT/desklogger.log" 2>&1
DESK_LOGGER=$!
wait_for "$OUT/desklogger.log" CONFIGURED 10
bg env -u DISPLAY "$EX/wl_click_logger" 996633 400x300 title=logger-c >"$OUT/logger-c.log" 2>&1
LOGGER_C=$!
wait_for "$OUT/logger-c.log" CONFIGURED 10
sleep 1.5; shot desk-control
read -r cx0 cy0 <<<"$(convert "$OUT/desk-control.png" -alpha off -fill '#ff00ff' -opaque '#996633' -fill black +opaque '#ff00ff' \
    -format '%@' info: | awk -F'[x+]' '$1 == 400 && $2 == 300 {print $3, $4}')"
if [ -z "${cx0:-}" ]; then
    ko "desktop layer: the 400x300 test window was not found on screen"
else
    # The clock spans DX..DX+399 x DY..DY+199, the window ends at DX+199;
    # the demo's opaque red block (DX+170..DX+229) straddles that edge.
    DX=$((cx0 + 200)) DY=$((cy0 + 50))
    IN=$((DX + 180)) OUTX=$((DX + 220)) MY=$((DY + 100))
    deskdemo() { WDEBUG=1 demo "$@" --anchor top-left --offset "$DX,$DY" --size 400x200 --seconds 60; }
    deskdemo desk --layer desktop --layer-after 14 || ko "overlay did not start"
    sleep 1.5; shot desk
    check "desktop layer: the bottom layer (1), still click-through" bash -c \
        "grep -qE 'get_layer_surface\(.*, 1, (Some\()?\"$NS\"\)' '$OUT/desk.err' && grep -q 'set_input_region(wl_region' '$OUT/desk.err' && ! grep -q 'wl_region@[0-9]*\.add' '$OUT/desk.err'"
    check "desktop layer: visible over the desktop" near "$(pixel "$OUT/desk.png" "$OUTX" "$MY")" e01010 2
    check "desktop layer: an ordinary window over it covers it" near "$(pixel "$OUT/desk.png" "$IN" "$MY")" 996633 2
    bd=$(clicks "$OUT/desklogger.log"); bc=$(clicks "$OUT/logger-c.log")
    click "$OUTX" "$MY"; click $((DX + 390)) $((DY + 10))
    expect "desktop layer: clicks on the clock reach the desktop beneath (desktop / window)" \
        "$(($(clicks "$OUT/desklogger.log") - bd))/$(($(clicks "$OUT/logger-c.log") - bc))" 2/0
    bc=$(clicks "$OUT/logger-c.log"); click "$IN" "$MY"
    expect "  ... sanity: a click on the window over it reaches the window" $(($(clicks "$OUT/logger-c.log") - bc)) 1
    # KWin's "Show Desktop" (Meta+D) hides every window except docks, the
    # desktop and unmanaged ones; the clock must stay, on either layer.
    show_desktop_check desk desktop
    if wait_for "$OUT/desk.log" "EVENT switched" 20; then
        sleep 1; shot desk-above
        check "live desktop -> above: on top of the window at once" bash -c \
            "near \$(pixel '$OUT/desk-above.png' $IN $MY) e01010 2 && near \$(pixel '$OUT/desk-above.png' $OUTX $MY) e01010 2"
        show_desktop_check desk-above above
    else
        ko "live desktop -> above: the demo did not switch"
    fi
    stop_demo
    deskdemo desk2 --layer-after 3 || ko "overlay did not start"
    sleep 1.5; shot desk2-before
    wait_for "$OUT/desk2.log" "EVENT switched" 10; sleep 1.5; shot desk2-after
    check "live above -> desktop: under the window at once, still on the desktop" bash -c \
        "near \$(pixel '$OUT/desk2-before.png' $IN $MY) e01010 2 && near \$(pixel '$OUT/desk2-after.png' $IN $MY) 996633 2 && near \$(pixel '$OUT/desk2-after.png' $OUTX $MY) e01010 2"
    check "  ... by a new surface on the bottom layer (1)" grep -qE "get_layer_surface\\(.*, 1, (Some\\()?\"$NS\"\\)" "$OUT/desk2.err"
    stop_demo
fi
kill "$LOGGER_C" "$DESK_LOGGER" 2>/dev/null

# --------------------------- 3. nested KWin, two outputs at 150 % (KDE tester)
kill_kwin $SOCK
SOCK=wayland-hx-plat-kwin2
dbus-run-session -- "$KWIN" --x11-display ":$DNUM" --no-lockscreen --width $SW --height $SH --scale 1.5 \
    --output-count 2 --socket $SOCK >"$OUT/kwin-two.log" 2>&1 &
PIDS+=("$!")
for _ in $(seq 1 200); do [ -e "$XDG_RUNTIME_DIR/$SOCK" ] && break; sleep 0.1; done
sleep 2
export WAYLAND_DISPLAY=$SOCK
WINS=$(xwininfo -root -tree | grep -i '"KDE Wayland Compositor' | awk '{print $1}')
# Both output windows open at 0,0: move one aside so each can be captured.
xdotool windowmove "$(echo "$WINS" | head -1)" $((SW * 3 / 2 + 40)) 0
sleep 1
read -r PW PH <<<"$(xwininfo -id "$(echo "$WINS" | tail -1)" | awk '/^ *Width/ {w=$NF} /^ *Height/ {h=$NF} END {print w, h}')"
for a in top-right bottom-left; do
    for o in 24 0; do
        demo "two-$a-$o" --output all --anchor "$a" --offset "$o,$o" --insets 30 --seconds 5 ||
            { ko "two outputs $a: overlay did not start"; continue; }
        sleep 1.5
        check "  ... shown on both outputs" grep -q 'showing=\["X11-0", "X11-1"\]' "$OUT/two-$a-$o.log"
        # The scale KWin really applied (KWin 6 ignores --scale for the output).
        sc=$(awk '/EVENT output X11-0/ {sub("scale=", "", $5); print $5; exit}' "$OUT/two-$a-$o.log")
        p() { awk -v v="$1" -v s="$sc" 'BEGIN {printf "%d", v * s + 0.5}'; }
        read -r x y <<<"$(expected_pos "$a" "$(p $o)" "$(p $o)" "$(p 240)" "$(p 80)" "$PW" "$PH")"
        n=0
        for w in $WINS; do
            n=$((n + 1))
            import -window "$w" "$OUT/two-$a-$o-$n.png" 2>/dev/null
            expect "scale $sc, output $n, insets 30, $a +$o+$o: panel $o logical px (= $(p $o) px) from the edges" \
                "$(bbox "$OUT/two-$a-$o-$n.png" 00c000 2%)" "$(p 240)x$(p 80)+$x+$y"
        done
        stop_demo
    done
done

summary "KWin Wayland"
