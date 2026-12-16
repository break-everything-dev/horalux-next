#!/usr/bin/env bash
# Measure the platform backend's own cost: RSS and CPU of `overlay_demo`
# presenting a changed 240x80 frame once per second for 60 s, wake-ups
# (context switches) while ticking and while idle, and RSS after `hide`.
# Runs on Xvfb + picom (X11 backend) and on headless sway (layer-shell).
#
# Usage: scripts/verify-perf.sh [seconds, default 60] [display-number 50-69, default 58]
# Build first (representative numbers): cargo build -p horalux-platform --examples --release
#   (EXAMPLES=target/debug/examples to measure a debug build)
set -u
SECS=${1:-60}
DNUM=${2:-58}
HX_ROOT=$(cd "$(dirname "$0")/.." && pwd)
export EXAMPLES=${EXAMPLES:-${CARGO_TARGET_DIR:-$HX_ROOT/target}/release/examples}
. "$(dirname "$0")/platform/common.sh"
OUT=${OUT:-$(mktemp -d /tmp/hx-plat-perf-XXXX)}
mkdir -p "$OUT"
HZ=$(getconf CLK_TCK)
ctx() { awk '/^(voluntary|nonvoluntary)_ctxt_switches/ {s += $2} END {print s}' "/proc/$1/status"; }
hwm_kib() { awk '/^VmHWM/ {print $2}' "/proc/$1/status"; }
shm_kib() { awk '/^RssShmem/ {print $2}' "/proc/$1/status"; }
pixmap_kib() { # X server memory held for the client's pixmaps (0 without X)
    if [ -n "${DISPLAY:-}" ]; then echo $(($("$EX/x11_probe" pixmap-bytes "$1" 2>/dev/null || echo 0) / 1024)); else echo 0; fi
}

measure() { # label  (env already set)
    local label=$1 p t0 t1 c0 c1 r0 cpu
    "$EX/overlay_demo" --anchor top-right --tick >"$OUT/$label.log" 2>"$OUT/$label.err" &
    p=$!; PIDS+=("$p")
    wait_for "$OUT/$label.log" "EVENT ready" 10 || { ko "$label: overlay did not start"; return; }
    sleep 2
    r0=$(rss_kib $p); t0=$(cpu_ticks $p); c0=$(ctx $p)
    sleep "$SECS"
    t1=$(cpu_ticks $p); c1=$(ctx $p)
    cpu=$(awk -v t=$((t1 - t0)) -v hz="$HZ" -v s="$SECS" 'BEGIN {printf "%.3f", 100 * t / hz / s}')
    echo "   $label ticking: RSS $(rss_kib $p) KiB (start $r0, peak $(hwm_kib $p)), CPU $((t1 - t0)) ticks in ${SECS} s = $cpu %, $((c1 - c0)) wake-ups ($(grep -c 'EVENT ready' "$OUT/$label.log") presents)"
    check "$label: RSS <= 12 MiB while shown" test "$(rss_kib $p)" -le 12288
    check "$label: CPU < 0.5 % at one present per second" awk -v c="$cpu" 'BEGIN {exit !(c < 0.5)}'
    kill $p; wait $p 2>/dev/null
    # Idle: shown, nothing changes.
    "$EX/overlay_demo" --anchor top-right >"$OUT/$label-idle.log" 2>&1 &
    p=$!; PIDS+=("$p")
    wait_for "$OUT/$label-idle.log" "EVENT ready" 10
    sleep 2
    c0=$(ctx $p); t0=$(cpu_ticks $p); sleep 20; c1=$(ctx $p); t1=$(cpu_ticks $p)
    echo "   $label idle: $((c1 - c0)) wake-ups and $((t1 - t0)) CPU ticks in 20 s"
    check "$label: no wake-ups while idle" test $((c1 - c0)) -le 1
    kill $p; wait $p 2>/dev/null
    # Hide: memory goes back.
    "$EX/overlay_demo" --anchor top-right --size 1200x600 --hide-after 3 --seconds 30 >"$OUT/$label-hide.log" 2>&1 &
    p=$!; PIDS+=("$p")
    wait_for "$OUT/$label-hide.log" "EVENT ready" 10
    sleep 2
    local shown shm0 pix0 hidden shm1 pix1
    shown=$(rss_kib $p) shm0=$(shm_kib $p) pix0=$(pixmap_kib $p)
    wait_for "$OUT/$label-hide.log" "EVENT hidden" 10; sleep 0.5
    hidden=$(rss_kib $p) shm1=$(shm_kib $p) pix1=$(pixmap_kib $p)
    echo "   $label hide (1200x600 frame = 2813 KiB): process RSS $shown -> $hidden KiB," \
        "shared-memory buffers $shm0 -> $shm1 KiB, X server pixmaps $pix0 -> $pix1 KiB"
    echo "   (the frame itself belongs to the caller; glibc may keep its freed heap pages)"
    check "$label: hide frees the backend's buffers (shm + server pixmaps: $((shm0 + pix0)) -> $((shm1 + pix1)) KiB)" \
        test $((shm0 + pix0)) -ge 2700 -a $((shm1 + pix1)) -eq 0
    kill $p; wait $p 2>/dev/null
}

echo "== platform performance ($SECS s per run, binaries from $EX), out=$OUT"
# --------------------------------------------------- X11: Xvfb + picom
export DISPLAY=:$DNUM
unset WAYLAND_DISPLAY
[ -e "/tmp/.X$DNUM-lock" ] && { echo "display :$DNUM is taken"; exit 2; }
bg Xvfb ":$DNUM" -screen 0 1280x720x24 +extension COMPOSITE -nolisten tcp -noreset 2>"$OUT/xvfb.log"
for _ in $(seq 1 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
bg openbox --sm-disable >"$OUT/openbox.log" 2>&1
sleep 1
bg picom --backend xrender --no-fading-openclose >"$OUT/picom.log" 2>&1
sleep 2
measure x11
cleanup; PIDS=()
unset DISPLAY

# ------------------------------------------------------ Wayland: sway
export XDG_RUNTIME_DIR="$OUT/run"
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
printf 'output HEADLESS-1 resolution 1280x720 bg #204060 solid_color\nxwayland disable\n' >"$OUT/sway.conf"
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman sway -c "$OUT/sway.conf" >"$OUT/sway.log" 2>&1 &
PIDS+=("$!")
for _ in $(seq 1 50); do wayland_socket "$XDG_RUNTIME_DIR" >/dev/null && break; sleep 0.1; done
ln -sf "$(wayland_socket "$XDG_RUNTIME_DIR")" "$XDG_RUNTIME_DIR/wayland-hx-plat-perf"
export WAYLAND_DISPLAY=wayland-hx-plat-perf
sleep 1
measure layer-shell

summary "performance"
