#!/usr/bin/env bash
# What the Horalux daemon costs, per display backend and mode: memory (RSS,
# PSS and private dirty pages from /proc/PID/smaps_rollup), CPU ticks and
# wake-ups (voluntary context switches) over a measurement window.
#
# Every mode runs its own daemon in a private environment (config, runtime
# directory) and, for display backends, on its own display server, so the
# daemons cannot wake each other. Modes, all with the default style (glass,
# digital, 24 h):
#   always    the clock stays on screen, no seconds (1 wake-up per minute)
#   seconds   seconds shown (1 wake-up per second)
#   interval  every 30 s for 8 s with the default 250 ms fade; memory is
#             sampled in the shown and in the hidden phase
#   paused    `horalux hide` after start (no wake-ups at all)
#
# Usage: scripts/perf.sh [backend] [seconds]
#   backend  none (headless, default) | x11 (Xvfb + Openbox + picom) |
#            sway (headless sway) | kwin (KWin Wayland, virtual)
#   seconds  measurement window per mode, default 65
# Environment:
#   HORALUX_BIN  the binary to measure (default target/release/horalux)
#   MODES        subset of "always seconds interval paused"
#   DNUM         first X display number (default 60; one per mode)
#   CONFIG_EXTRA TOML appended to every mode's config (e.g. '[appearance]
#                scale = 2' to see what a bigger clock costs)
#   OUT          artifact directory (default: a new /tmp/hx-perf-* directory)
# Prints one line per mode and a Markdown table. Reading /proc does not wake
# the daemon, so the measurement does not disturb what it measures.
set -u
BACKEND=${1:-none}
SECS=${2:-65}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
HX=${HORALUX_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release/horalux}
MODES=${MODES:-always seconds interval paused}
DNUM=${DNUM:-60}
OUT=${OUT:-$(mktemp -d /tmp/hx-perf-XXXX)}
mkdir -p "$OUT"
[ -x "$HX" ] || { echo "build first: cargo build --release -p horalux ($HX missing)"; exit 2; }
PIDS=()
cleanup() {
    local i
    for ((i = ${#PIDS[@]} - 1; i >= 0; i--)); do kill "${PIDS[i]}" 2>/dev/null; done
    sleep 0.5
    for i in "${PIDS[@]}"; do kill -9 "$i" 2>/dev/null; done
    # dbus-run-session does not always take KWin down with it.
    [ "$BACKEND" = kwin ] && pkill -f -- "--socket wayland-hx-perf-kwin-[0-9]" 2>/dev/null
    return 0
}
trap cleanup EXIT

kib() { awk -v k="$1" '$1 == k":" {print $2; exit}' "$2" 2>/dev/null; }
ticks() { awk '{print $14 + $15}' "/proc/$1/stat" 2>/dev/null; }
vctx() { awk '/^voluntary_ctxt_switches/ {print $2}' "/proc/$1/status" 2>/dev/null; }
ictx() { awk '/^nonvoluntary_ctxt_switches/ {print $2}' "/proc/$1/status" 2>/dev/null; }
# "RSS PSS PrivateDirty" in KiB, from smaps_rollup.
mem() { awk '/^Rss:/ {r=$2} /^Pss:/ {p=$2} /^Private_Dirty:/ {d=$2} END {print r, p, d}' "/proc/$1/smaps_rollup" 2>/dev/null; }
mib() { awk -v k="$1" 'BEGIN {printf "%.1f", k / 1024}'; }

config_for() {
    case $1 in
        seconds) printf '[clock]\nseconds = true\n' ;;
        interval) printf '[behavior]\nmode = "interval"\nevery = "30s"\nduration = "8s"\n' ;;
        *) ;;
    esac
    [ -n "${CONFIG_EXTRA:-}" ] && printf '%s\n' "$CONFIG_EXTRA"
}

# Start the display server for mode number $1 and write the variables a
# client needs ("DISPLAY=..." or "WAYLAND_DISPLAY=... XDG_RUNTIME_DIR=...")
# to $2/vars. Not in a subshell: the servers' PIDs must reach PIDS.
start_server() {
    local i=$1 dir=$2 n s
    case $BACKEND in
        none) echo "HORALUX_BACKEND=none" >"$dir/vars" ;;
        x11)
            n=$((DNUM + i))
            [ -e "/tmp/.X$n-lock" ] && { echo "display :$n is taken" >&2; return 1; }
            Xvfb ":$n" -screen 0 1280x720x24 +extension COMPOSITE -nolisten tcp -noreset >"$dir/xvfb.log" 2>&1 &
            PIDS+=($!)
            for _ in $(seq 1 50); do DISPLAY=:$n xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
            DISPLAY=:$n openbox --sm-disable >"$dir/openbox.log" 2>&1 &
            PIDS+=($!)
            sleep 1
            DISPLAY=:$n picom --backend xrender --no-fading-openclose >"$dir/picom.log" 2>&1 &
            PIDS+=($!)
            sleep 1
            echo "DISPLAY=:$n" >"$dir/vars"
            ;;
        sway | kwin)
            local xdg=$dir/xdg sock=wayland-hx-perf-$BACKEND-$i
            mkdir -p "$xdg" && chmod 700 "$xdg"
            if [ "$BACKEND" = sway ]; then
                printf 'output HEADLESS-1 resolution 1280x720 bg #204060 solid_color\nxwayland disable\n' >"$dir/sway.conf"
                env -u DISPLAY -u WAYLAND_DISPLAY XDG_RUNTIME_DIR="$xdg" WLR_BACKENDS=headless \
                    WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman sway -c "$dir/sway.conf" >"$dir/sway.log" 2>&1 &
                PIDS+=($!)
                s=
                for _ in $(seq 1 50); do
                    for f in "$xdg"/wayland-[0-9]*; do
                        [[ $f =~ /wayland-[0-9]+$ ]] && [ -S "$f" ] && s=${f##*/} && break
                    done
                    [ -n "$s" ] && break
                    sleep 0.1
                done
                [ -n "$s" ] || { echo "sway did not start" >&2; return 1; }
                ln -sf "$s" "$xdg/$sock"
            else
                local kwin
                kwin=$(command -v kwin_wayland) || { echo "no kwin_wayland" >&2; return 1; }
                # A file capability may stop a container from running it: use a copy.
                "$kwin" --help >/dev/null 2>&1 || { cp "$kwin" "$OUT/kwin_wayland" 2>/dev/null; kwin=$OUT/kwin_wayland; }
                env -u DISPLAY -u WAYLAND_DISPLAY XDG_RUNTIME_DIR="$xdg" dbus-run-session -- "$kwin" --virtual \
                    --no-lockscreen --width 1280 --height 720 --socket "$sock" >"$dir/kwin.log" 2>&1 &
                PIDS+=($!)
                for _ in $(seq 1 100); do [ -S "$xdg/$sock" ] && break; sleep 0.1; done
                [ -S "$xdg/$sock" ] || { echo "kwin did not start" >&2; return 1; }
                sleep 2
            fi
            echo "WAYLAND_DISPLAY=$sock XDG_RUNTIME_DIR=$xdg" >"$dir/vars"
            ;;
        *) echo "unknown backend $BACKEND" >&2; return 1 ;;
    esac
}

# Run one mode in the background; results go to $OUT/MODE/result.
run_mode() {
    local i=$1 mode=$2 dir=$OUT/$2 vars p
    mkdir -p "$dir"/{home,config/horalux,data,state,cache,rt}
    chmod 700 "$dir/rt"
    start_server "$i" "$dir" || { echo "failed" >"$dir/result"; return; }
    vars=$(cat "$dir/vars")
    config_for "$mode" >"$dir/config/horalux/config.toml"
    (
        unset DISPLAY WAYLAND_DISPLAY HORALUX_BACKEND HORALUX_CONFIG HORALUX_SOCKET
        export HOME=$dir/home XDG_CONFIG_HOME=$dir/config XDG_DATA_HOME=$dir/data XDG_STATE_HOME=$dir/state \
            XDG_CACHE_HOME=$dir/cache HORALUX_RUNTIME_DIR=$dir/rt/horalux HORALUX_NO_SYSTEMD=1 NO_COLOR=1
        for v in $vars; do export "${v?}"; done
        # A copy per mode, so that the daemons do not share the binary's
        # pages (PSS as with one daemon per session).
        # (Synced: pages not yet written back would count as dirty.)
        cp "$HX" "$dir/horalux" && sync "$dir/horalux"
        "$dir/horalux" daemon >"$dir/daemon.log" 2>&1 &
        p=$!
        echo "$p" >"$dir/pid"
        for _ in $(seq 1 100); do "$HX" status >/dev/null 2>&1 && break; sleep 0.1; done
        [ "$mode" = paused ] && "$HX" hide >/dev/null
        sleep 3
        local t0 v0 i0 now s shown="" hidden="" end
        t0=$(ticks "$p") v0=$(vctx "$p") i0=$(ictx "$p")
        end=$(($(date +%s) + SECS))
        while [ "$(date +%s)" -lt "$end" ]; do
            now=$(date +%s) s=$((now % 30))
            [ -z "$shown" ] && [ "$s" -ge 3 ] && [ "$s" -le 6 ] && shown=$(mem "$p")
            [ -z "$hidden" ] && [ "$s" -ge 18 ] && [ "$s" -le 24 ] && hidden=$(mem "$p")
            sleep 1
        done
        echo "$(mem "$p") $(kib VmHWM "/proc/$p/status") $(($(ticks "$p") - t0)) $(($(vctx "$p") - v0))" \
            "$(($(ictx "$p") - i0)) ${shown:-- - -} ${hidden:-- - -}" >"$dir/result"
        kill "$p"
        wait "$p" 2>/dev/null
    ) &
    PIDS+=($!)
}

echo "== horalux daemon cost: backend $BACKEND, $SECS s per mode, binary $HX ($(stat -c %s "$HX") bytes), out=$OUT"
i=0
for m in $MODES; do
    run_mode "$i" "$m"
    i=$((i + 1))
done
# Wait for the measuring subshells (not the servers).
for m in $MODES; do
    for _ in $(seq 1 $((SECS + 40))); do [ -s "$OUT/$m/result" ] && break; sleep 1; done
done

echo
echo "| backend | mode | RSS MiB | PSS MiB | private dirty MiB | peak RSS MiB | CPU ticks | wake-ups | involuntary |"
echo "|---|---|---|---|---|---|---|---|---|"
for m in $MODES; do
    read -r rss pss dirty hwm cpu vol inv srss spss sdirty hrss hpss hdirty <"$OUT/$m/result" 2>/dev/null || {
        echo "| $BACKEND | $m | failed (see $OUT/$m) |"
        continue
    }
    if [ "$m" = interval ]; then
        echo "| $BACKEND | interval, shown | $(mib "$srss") | $(mib "$spss") | $(mib "$sdirty") | $(mib "$hwm") | $cpu | $vol | $inv |"
        echo "| $BACKEND | interval, hidden | $(mib "$hrss") | $(mib "$hpss") | $(mib "$hdirty") | | | | |"
    else
        echo "| $BACKEND | $m | $(mib "$rss") | $(mib "$pss") | $(mib "$dirty") | $(mib "$hwm") | $cpu | $vol | $inv |"
    fi
done
echo "(CPU ticks are 1/$(getconf CLK_TCK) s; wake-ups are voluntary context switches over $SECS s)"
