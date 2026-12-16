# shellcheck shell=bash
# Shared helpers for scripts/verify-*.sh (sourced, not run).
# EX, ANCHORS and the other settings below are read by the sourcing scripts:
# shellcheck disable=SC2034
#
# Conventions: every script starts its own servers on display numbers
# :50-:69 and Wayland sockets named wayland-hx-plat-*, keeps artifacts in
# $OUT, prints PASS/FAIL/SKIP lines, and kills everything it started (newest
# first) on exit.

HX_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
EX=${EXAMPLES:-${CARGO_TARGET_DIR:-$HX_ROOT/target}/debug/examples}
PIDS=()
PASS=0
FAIL=0
SKIP=0
BG=${BG:-204060}

# Every process the script starts inherits this marker, so cleanup also finds
# those that outlive their parent: the bus of `dbus-run-session` and the
# services it activates (xfconfd, at-spi) are re-parented to init.
export HX_PLAT_RUN="$$-$RANDOM"

cleanup() {
    local i p
    for ((i = ${#PIDS[@]} - 1; i >= 0; i--)); do kill "${PIDS[i]}" 2>/dev/null; done
    sleep 0.5
    for p in "${PIDS[@]}"; do kill -9 "$p" 2>/dev/null; done
    for p in $(grep -lz "^HX_PLAT_RUN=$HX_PLAT_RUN\$" /proc/[0-9]*/environ 2>/dev/null | cut -d/ -f3); do
        [ "$p" != $$ ] && kill "$p" 2>/dev/null
    done
    return 0
}
trap cleanup EXIT

ok() { echo "PASS  $*"; PASS=$((PASS + 1)); }
ko() { echo "FAIL  $*"; FAIL=$((FAIL + 1)); }
skip() { echo "SKIP  $*"; SKIP=$((SKIP + 1)); }
check() { local name=$1; shift; if "$@"; then ok "$name"; else ko "$name"; fi; }
expect() { if [ "$2" = "$3" ]; then ok "$1 (got $2)"; else ko "$1 (expected $3, got $2)"; fi; }
bg() { "$@" & PIDS+=($!); }
summary() { echo "== $1: $PASS passed, $FAIL failed, $SKIP skipped (artifacts in $OUT)"; [ "$FAIL" -eq 0 ]; }

wait_for() { # file pattern seconds
    local i
    for i in $(seq 1 $(($3 * 10))); do grep -q -- "$2" "$1" 2>/dev/null && return 0; sleep 0.1; done
    return 1
}

# Pixel colour of a PNG as lowercase rrggbb.
pixel() { convert "$1" -alpha off -format "%[hex:p{$2,$3}]" info: 2>/dev/null | cut -c1-6 | tr 'A-F' 'a-f'; }

# Whether colour $1 (rrggbb) is within $3 (default 4) of colour $2 per channel.
near() {
    local a=$1 b=$2 t=${3:-4} i
    [ ${#a} -eq 6 ] || return 1
    for i in 0 2 4; do
        local d=$((16#${a:i:2} - 16#${b:i:2}))
        [ ${d#-} -le "$t" ] || return 1
    done
}
not_near() { ! near "$@"; }

# Bounding box "WxH+X+Y" of the pixels of colour $2 in $1 (exact, or within
# fuzz $3, e.g. 2%).
bbox() {
    convert "$1" -alpha off -fuzz "${3:-0}" -fill '#ff00ff' -opaque "#$2" -fuzz 0 -fill black +opaque '#ff00ff' -fill white -opaque '#ff00ff' \
        -format '%@' info: 2>/dev/null
}

# Expected top-left of a W x H frame anchored with offset (OX, OY) on a
# SW x SH screen: "X Y".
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

# Blend of premultiplied white at 40 % (0x66) over colour $1: what the demo's
# translucent fill looks like when composited.
blend40() {
    local c=$1 out="" i
    for i in 0 2 4; do out+=$(printf '%02x' $(((16#${c:i:2} * 153 + 127) / 255 + 102))); done
    echo "$out"
}

# The first Wayland socket (wayland-N) in directory $1, by name; empty if none.
wayland_socket() {
    local f
    for f in "$1"/wayland-[0-9]*; do
        case $f in *.lock) continue ;; esac
        [ -S "$f" ] && { basename "$f"; return 0; }
    done
    return 1
}

# CPU ticks (utime + stime) and RSS (KiB) of a process.
cpu_ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }
rss_kib() { awk '/^VmRSS/ {print $2}' "/proc/$1/status"; }
export -f pixel near not_near 2>/dev/null

# Placement by insets: with a 30 px shadow margin around a 240x80 panel
# (overlay_demo --insets 30, declared as the frame's insets), the panel's
# visible edge must land exactly `offset` px from the screen edges; with
# offset 0 the shadow sticks out and is cropped. Uses the calling script's
# demo/shot/stop_demo and SW/SH.
insets_checks() {
    local a o x y sx ref got
    for a in top-right bottom-left; do
        for o in 24 0; do
            demo "insets-$a-$o" --anchor "$a" --offset "$o,$o" --insets 30 --seconds 4 ||
                { ko "insets $a +$o+$o: overlay did not start"; continue; }
            sleep 1
            shot "insets-$a-$o"
            read -r x y <<<"$(expected_pos "$a" "$o" "$o" 240 80 "$SW" "$SH")"
            expect "insets 30, $a +$o+$o: visible panel exactly at the offset" \
                "$(bbox "$OUT/insets-$a-$o.png" 00c000)" "240x80+$x+$y"
            if [ "$o" = 24 ]; then
                if [ "$a" = top-right ]; then sx=$((x - 12)); else sx=$((x + 240 + 12)); fi
                ref=$(pixel "$OUT/insets-$a-$o.png" "$sx" $((SH / 2)))
                got=$(pixel "$OUT/insets-$a-$o.png" "$sx" $((y + 40)))
                if [ "${COMPOSITED:-yes}" = no ]; then
                    skip "  ... shadow beside the panel (no compositing: the shape cuts it away)"
                elif near "$ref" 000000 8; then
                    skip "  ... shadow beside the panel (black background: not visible)"
                else
                    check "  ... its shadow is drawn beside it ($got darker than $ref)" not_near "$got" "$ref" 6
                fi
            fi
            stop_demo
        done
    done
}
