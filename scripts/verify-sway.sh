#!/usr/bin/env bash
# Verify the layer-shell backend on headless sway (wlroots): protocol setup
# (overlay/top layer, anchors, exclusive zone, keyboard, empty input region,
# no frame callbacks), placement of all 9 anchors, transparency,
# click-through with real wl_pointer events (virtual pointer + swaymsg) and a
# control, full-screen windows (overlay vs top layer), fractional scaling
# (wp_fractional_scale_v1 + viewporter, 1:1 buffer), output hotplug, opacity,
# atomic resize, hide/show and idle behaviour.
#
# Usage: scripts/verify-sway.sh
# Needs: sway 1.8+, grim, ImageMagick.
# Build first: cargo build -p horalux-platform --examples
set -u
. "$(dirname "$0")/platform/common.sh"
OUT=${OUT:-$(mktemp -d /tmp/hx-plat-sway-XXXX)}
mkdir -p "$OUT"
SW=1280 SH=720

# Private runtime dir: our own Wayland socket and sway IPC socket.
export XDG_RUNTIME_DIR="$OUT/run"
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
unset DISPLAY WAYLAND_DISPLAY SWAYSOCK
cat >"$OUT/sway.conf" <<EOF
output HEADLESS-1 resolution ${SW}x${SH} position 0,0 bg #$BG solid_color
default_border none
focus_follows_mouse no
xwayland disable
for_window [app_id="click-logger"] floating enable, resize set 680 360, move position 300 180
for_window [app_id="logger-b"] floating enable, resize set 300 200, move position 880 450
for_window [app_id="logger-c"] floating enable, resize set 360 320, move position 640 200
EOF
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman sway -c "$OUT/sway.conf" >"$OUT/sway.log" 2>&1 &
PIDS+=("$!")
SWAYSOCK=
for _ in $(seq 1 50); do
    for f in "$XDG_RUNTIME_DIR"/sway-ipc.*.sock; do [ -S "$f" ] && SWAYSOCK=$f; done
    [ -n "$SWAYSOCK" ] && break
    sleep 0.1
done
[ -n "$SWAYSOCK" ] || { echo "sway did not start; see $OUT/sway.log"; exit 1; }
export SWAYSOCK
SOCK=$(wayland_socket "$XDG_RUNTIME_DIR")
ln -sf "$SOCK" "$XDG_RUNTIME_DIR/wayland-hx-plat-sway"
export WAYLAND_DISPLAY=wayland-hx-plat-sway
echo "== sway verification: WAYLAND_DISPLAY=$WAYLAND_DISPLAY out=$OUT"
"$EX/overlay_demo" --env >"$OUT/env.txt" 2>&1
sed 's/^/   /' "$OUT/env.txt"
check "detect: sway, layer-shell, fractional scale, viewporter" bash -c \
    "grep -q 'compositor: *sway' '$OUT/env.txt' && grep -q 'backend: *layer-shell' '$OUT/env.txt' && grep -q 'fractional scale: *yes' '$OUT/env.txt' && grep -q 'viewporter: *yes' '$OUT/env.txt'"

bg "$EX/wl_virtual_pointer" >"$OUT/vp.log" 2>&1
wait_for "$OUT/vp.log" ready 5

demo() { # log args... ; sets DEMO
    WAYLAND_DEBUG=${WDEBUG:-0} RUST_LOG=info,horalux_platform=debug "$EX/overlay_demo" "${@:2}" >"$OUT/$1.log" 2>"$OUT/$1.err" &
    DEMO=$!; PIDS+=("$DEMO")
    wait_for "$OUT/$1.log" "EVENT ready" 10
}
stop_demo() { kill "$DEMO" 2>/dev/null; wait "$DEMO" 2>/dev/null; sleep 0.3; }
shot() { grim "$OUT/$1.png" 2>/dev/null; }
clicks() { grep -c '^CLICK' "$1" 2>/dev/null || true; }
click() { # then park the pointer in a corner, out of later screenshots' way
    swaymsg -q seat - cursor set "$1" "$2"; swaymsg -q seat - cursor press button1; swaymsg -q seat - cursor release button1
    sleep 0.3; swaymsg -q seat - cursor set $((SW - 2)) $((SH - 2))
}

# --------------------------------------------------------------- protocol
WDEBUG=1 demo proto --anchor top-right --offset 30,20 --seconds 6
sleep 4
E="$OUT/proto.err"
check "layer surface on the overlay layer (3), namespace horalux" grep -qE 'get_layer_surface\(.*, 3, (Some\()?"horalux"\)' "$E"
check "exclusive zone 0, keyboard interactivity none" bash -c \
    "grep -q 'set_exclusive_zone(0)' '$E' && grep -q 'set_keyboard_interactivity(0)' '$E'"
check "empty input region (created, no rectangles added)" bash -c \
    "grep -q 'set_input_region(wl_region' '$E' && ! grep -q 'wl_region@[0-9]*\.add' '$E'"
check "anchor top|right (9), margins 20/30, logical size 240x80" bash -c \
    "grep -q 'set_anchor(9)' '$E' && grep -q 'set_margin(20, 30, 0, 0)' '$E' && grep -q 'set_size(240, 80)' '$E'"
check "buffer attached after the first configure, viewport 240x80" bash -c \
    "grep -q 'wp_viewport@[0-9]*.set_destination(240, 80)' '$E' && grep -qE 'create_buffer\((new id )?wl_buffer@[0-9]*, 0, 240, 80, 960, 0\)' '$E'"
check "no frame callbacks requested" bash -c "! grep -q 'wl_surface@[0-9]*\.frame(' '$E'"
n1=$(grep -c ' -> ' "$E")
sleep 2
n2=$(grep -c ' -> ' "$E")
expect "idle: no requests while nothing changes (2 s)" $((n2 - n1)) 0
stop_demo
WDEBUG=1 demo proto-top --over-fullscreen false --seconds 2
check "over_fullscreen = false uses the top layer (2)" grep -qE 'get_layer_surface\(.*, 2, (Some\()?"horalux"\)' "$OUT/proto-top.err"
stop_demo

# -------------------------------------------------------------- placement
W=240 H=80
for a in $ANCHORS; do
    demo "anchor-$a" --anchor "$a" --offset 30,20 --seconds 3 || { ko "$a: overlay did not start"; continue; }
    sleep 0.8
    shot "anchor-$a"
    read -r x y <<<"$(expected_pos "$a" 30 20 $W $H $SW $SH)"
    expect "anchor $a +30+20: frame rectangle" "$(bbox "$OUT/anchor-$a.png" 00c000)" "${W}x${H}+$x+$y"
    if [ "$a" = center ]; then
        check "center: red block opaque" near "$(pixel "$OUT/anchor-$a.png" $((x + 120)) $((y + 40)))" e01010 2
        check "center: hole shows the background" near "$(pixel "$OUT/anchor-$a.png" $((x + 20)) $((y + 40)))" $BG 2
        check "center: translucent fill blended" near "$(pixel "$OUT/anchor-$a.png" $((x + 200)) $((y + 40)))" "$(blend40 $BG)" 3
    fi
    stop_demo
done

# ------------------------------------------- placement by insets (shadows)
WDEBUG=1 insets_checks
check "offset 0: shadow cropped at the output edge (270x110 surface, margins 0)" bash -c \
    "grep -q 'set_size(270, 110)' '$OUT/insets-top-right-0.err' && grep -q 'set_margin(0, 0, 0, 0)' '$OUT/insets-top-right-0.err' && ! grep -q 'set_margin(.*-' '$OUT/insets-top-right-0.err'"

# ---------------------------------------- click-through over a toplevel
bg "$EX/wl_click_logger" 336699 >"$OUT/logger-a.log"
LOGGER_A=$!
wait_for "$OUT/logger-a.log" CONFIGURED 10
sleep 1
demo main --anchor center --offset 0,0 --size 400x200 --seconds 120 || ko "overlay did not start"
sleep 1
shot main
# Overlay 400x200 centred: x 440..839, y 260..459; logger-a at 300..979 x 180..539.
check "overlay drawn above the toplevel" near "$(pixel "$OUT/main.png" 640 360)" e01010 2
check "fill blended over the toplevel" near "$(pixel "$OUT/main.png" 800 300)" "$(blend40 336699)" 3
b=$(clicks "$OUT/logger-a.log")
click 640 360; click 441 300; click 800 300; click 460 360
expect "click-through: clicks on the overlay reach the toplevel underneath" $(($(clicks "$OUT/logger-a.log") - b)) 4
# Control: a toplevel above takes the click; the one below gets nothing.
bg "$EX/wl_click_logger" 996633 title=logger-b >"$OUT/logger-b.log"
LOGGER_B=$!
wait_for "$OUT/logger-b.log" CONFIGURED 10
sleep 1
ba=$(clicks "$OUT/logger-a.log"); bb=$(clicks "$OUT/logger-b.log")
click 940 500
expect "control: an ordinary toplevel above takes the click (above / below)" \
    "$(($(clicks "$OUT/logger-b.log") - bb))/$(($(clicks "$OUT/logger-a.log") - ba))" 1/0
stop_demo

# -------------------------------------------------- full-screen windows
swaymsg -q '[app_id="click-logger"]' fullscreen enable; sleep 1
demo fs-over --anchor center --offset 0,0 --size 400x200 --seconds 30 || ko "overlay did not start"
sleep 1; shot fs-over
check "over_fullscreen = true (overlay layer): above a full-screen window" near "$(pixel "$OUT/fs-over.png" 640 360)" e01010 2
b=$(clicks "$OUT/logger-a.log"); click 640 360
expect "  ... and click-through to it" $(($(clicks "$OUT/logger-a.log") - b)) 1
stop_demo
demo fs-under --anchor center --offset 0,0 --size 400x200 --seconds 30 --over-fullscreen false || ko "overlay did not start"
sleep 1; shot fs-under
check "over_fullscreen = false (top layer): hidden under a full-screen window" near "$(pixel "$OUT/fs-under.png" 640 360)" 336699 2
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
swaymsg -q '[app_id="click-logger"]' fullscreen disable; sleep 1; shot fs-left
check "  ... and visible when it leaves full-screen" near "$(pixel "$OUT/fs-left.png" 640 360)" e01010 2
stop_demo

# ------------------------------------------------ opacity, resize, hide
demo opacity --anchor center --offset 0,0 --size 400x200 --seconds 30 --opacity 0.5 || ko "overlay did not start"
sleep 1; shot opacity
check "opacity 0.5 halves the red block (over the toplevel)" near "$(pixel "$OUT/opacity.png" 640 360)" 8a3b55 4
stop_demo
WDEBUG=1 demo grow --anchor top-right --offset 30,20 --tick --grow --seconds 30 || ko "overlay did not start"
nth_ready() {
    for _ in $(seq 1 50); do [ "$(grep -c 'EVENT ready' "$OUT/grow.log")" -ge "$1" ] && break; sleep 0.1; done
    sleep 0.4
}
nth_ready 2; shot grow
read -r x y <<<"$(expected_pos top-right 30 20 320 80 $SW $SH)"
expect "resized frame (320 wide) re-anchored top-right" "$(bbox "$OUT/grow.png" 00c000)" "320x80+$x+$y"
nth_ready 3; shot grow2
read -r x y <<<"$(expected_pos top-right 30 20 240 80 $SW $SH)"
expect "  ... and back to 240 wide" "$(bbox "$OUT/grow2.png" 00c000)" "240x80+$x+$y"
check "  ... new size, buffer and viewport in one commit" bash -c "awk '
    /set_size\(320, 80\)/ {s=1} s && /attach\(/ {a=1} s && a && /set_destination\(320, 80\)/ {v=1}
    s && /wl_surface@[0-9]*\.commit\(\)/ { if (a && v) ok=1; s=a=v=0 } END {exit !ok}' '$OUT/grow.err'"
stop_demo
WDEBUG=1 demo hide --anchor center --hide-after 1 --seconds 30 || ko "overlay did not start"
sleep 1.8
check "hide destroys the layer surface and its buffers" bash -c \
    "grep -q 'zwlr_layer_surface_v1@[0-9]*\.destroy()' '$OUT/hide.err' && grep -q 'wl_buffer@[0-9]*\.destroy()' '$OUT/hide.err'"
sleep 2
check "present after hide creates a new surface" bash -c "[ \$(grep -c 'get_layer_surface' '$OUT/hide.err') -ge 2 ]"
stop_demo

# --------------------------------------------------- fractional scaling
swaymsg -q output HEADLESS-1 scale 1.5 bg "#$BG" solid_color; sleep 1
WDEBUG=1 demo frac --anchor top-right --offset 30,20 --seconds 30 || ko "overlay did not start"
sleep 1.5
shot frac
check "compositor's preferred scale 1.5 received" grep -qE 'preferred_scale(, )?\(180\)' "$OUT/frac.err"
check "rendered at 1.5 (directly, or after a scale-changed event)" grep -q 'EVENT render scale=1.500' "$OUT/frac.log"
check "360x120 buffer shown through a 240x80 viewport" bash -c \
    "grep -qE 'create_buffer\((new id )?wl_buffer@[0-9]*, 0, 360, 120, 1440, 0\)' '$OUT/frac.err' && grep -q 'set_destination(240, 80)' '$OUT/frac.err'"
# sway's pixman renderer filters edge rows by up to 3 levels at 1.5: compare with a 2 % fuzz.
expect "placement in physical px (offset 30,20 logical = 45,30)" "$(bbox "$OUT/frac.png" 00c000 2%)" "360x120+$((SW - 45 - 360))+30"
# Border 3 logical = 5 px (875..879), red block from 90 logical = 135 px (1010..).
check "crisp at 1.5: border is 5 px, red block starts at 1010 (no smearing)" bash -c "
    near \$(pixel '$OUT/frac.png' 879 90) 00c000 4 && not_near \$(pixel '$OUT/frac.png' 880 90) 00c000 40 &&
    near \$(pixel '$OUT/frac.png' 1010 90) e01010 4 && not_near \$(pixel '$OUT/frac.png' 1009 90) e01010 40"
stop_demo
demo frac-insets --anchor top-right --offset 30,20 --insets 23 --seconds 30 || ko "overlay did not start"
sleep 1.5; shot frac-insets
expect "scale 1.5 with a 23 px (35 physical px) shadow: panel still at 45,30 physical" \
    "$(bbox "$OUT/frac-insets.png" 00c000 2%)" "360x120+$((SW - 45 - 360))+30"
stop_demo
swaymsg -q output HEADLESS-1 scale 1 bg "#$BG" solid_color; sleep 1

# ---------------------------------------------------------------- hotplug
demo hotplug --output all --anchor top-left --offset 30,20 --seconds 30 || ko "overlay did not start"
swaymsg -q create_output; sleep 2
check "new output reported" grep -q 'EVENT outputs-changed' "$OUT/hotplug.log"
check "  ... and covered (output = all)" grep -q 'showing=\["HEADLESS-1", "HEADLESS-2"\]' "$OUT/hotplug.log"
swaymsg -q output HEADLESS-2 unplug; sleep 2
check "surface on the removed output closed" grep -q 'EVENT surface-closed' "$OUT/hotplug.log"
check "  ... back to one output" bash -c "grep 'EVENT ready' '$OUT/hotplug.log' | tail -1 | grep -q 'showing=\[\"HEADLESS-1\"\]'"
stop_demo

# ---------------------------------------------------------- desktop layer
# The clock 400x200 at the centre (440..839 x 260..459), a window over its
# right half (640..999), and a full-output layer surface on the background
# layer standing in for a desktop shell's wallpaper and icons.
kill "$LOGGER_A" "$LOGGER_B" 2>/dev/null
sleep 0.5
bg "$EX/wl_click_logger" "$BG" background title=desk-logger >"$OUT/desklogger.log"
wait_for "$OUT/desklogger.log" CONFIGURED 10
bg "$EX/wl_click_logger" 996633 title=logger-c >"$OUT/logger-c.log"
wait_for "$OUT/logger-c.log" CONFIGURED 10
sleep 1
WDEBUG=1 demo desk --layer desktop --anchor center --offset 0,0 --size 400x200 --seconds 60 --layer-after 6 ||
    ko "overlay did not start"
sleep 1.5; shot desk
check "desktop layer: the bottom layer (1)" grep -qE 'get_layer_surface\(.*, 1, (Some\()?"horalux"\)' "$OUT/desk.err"
check "desktop layer: visible over the desktop" near "$(pixel "$OUT/desk.png" 620 360)" e01010 2
check "desktop layer: an ordinary window over it covers it" near "$(pixel "$OUT/desk.png" 660 360)" 996633 2
bd=$(clicks "$OUT/desklogger.log"); bc=$(clicks "$OUT/logger-c.log")
click 620 360; click 460 360
expect "desktop layer: clicks on the clock reach the desktop beneath (desktop / window)" \
    "$(($(clicks "$OUT/desklogger.log") - bd))/$(($(clicks "$OUT/logger-c.log") - bc))" 2/0
bc=$(clicks "$OUT/logger-c.log"); click 700 360
expect "  ... sanity: a click on the window over it reaches the window" $(($(clicks "$OUT/logger-c.log") - bc)) 1
wait_for "$OUT/desk.log" "EVENT switched" 10; sleep 1; shot desk-above
check "live desktop -> above: on top of the window at once" bash -c \
    "near \$(pixel '$OUT/desk-above.png' 660 360) e01010 2 && near \$(pixel '$OUT/desk-above.png' 620 360) e01010 2"
stop_demo
demo desk2 --anchor center --offset 0,0 --size 400x200 --seconds 60 --layer-after 3 || ko "overlay did not start"
sleep 1.5; shot desk2-before
wait_for "$OUT/desk2.log" "EVENT switched" 10; sleep 1; shot desk2-after
check "live above -> desktop: under the window at once, still on the desktop" bash -c \
    "near \$(pixel '$OUT/desk2-before.png' 660 360) e01010 2 && near \$(pixel '$OUT/desk2-after.png' 660 360) 996633 2 && near \$(pixel '$OUT/desk2-after.png' 620 360) e01010 2"
stop_demo

summary "sway"
