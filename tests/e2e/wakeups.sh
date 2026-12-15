#!/usr/bin/env bash
# Cost of a running clock, headless (the daemon's own logic, no display
# traffic): wake-ups (context switches) and CPU over 65 s in each mode, run in
# parallel. One wake-up per minute without seconds, one per second with
# seconds, none at all while paused, two per appearance in interval mode.
# With DISPLAY set to an idle X session and HX_WAKEUPS_X11=1 the same runs
# use the X11 backend, one after the other (about 6 minutes): clocks on the
# same display would wake each other.
#
# Usage: tests/e2e/wakeups.sh               (about 70 s)
# Needs: the release binary, python3.
. "$(dirname "$0")/lib.sh"
need_bins
need python3
SECS=${HX_WAKEUPS_SECS:-65}
if [ "${HX_WAKEUPS_X11:-0}" = 1 ]; then HX_BACKEND=x11; else HX_BACKEND=none; unset DISPLAY WAYLAND_DISPLAY; fi

measure() { # name config [command after start]; writes $T/NAME.result
    (
        hx_env "$1"
        printf '%s\n' "$2" >"$CFG"
        "$HX" daemon >"$HXE/d.log" 2>&1 &
        P=$!
        wait_daemon
        [ -n "${3:-}" ] && hx $3 >/dev/null
        sleep 2
        c0=$(ctx_switches "$P") t0=$(cpu_ticks "$P")
        sleep "$SECS"
        c1=$(ctx_switches "$P") t1=$(cpu_ticks "$P")
        rss=$(awk '/VmRSS/ {print $2}' "/proc/$P/status")
        echo "$((c1 - c0)) $((t1 - t0)) $rss" >"$T/$1.result"
        kill "$P"
        wait "$P" 2>/dev/null
    ) &
    PIDS+=($!)
    [ "$HX_BACKEND" = x11 ] && wait
    return 0
}
measure always ''
measure seconds $'[clock]\nseconds = true'
measure paused '' hide
measure interval $'[behavior]\nmode = "interval"\nevery = "20s"\nduration = "3s"\nfade = "0s"'
measure analog $'[clock]\nface = "analog"'
echo "== wake-ups over $SECS s, backend $HX_BACKEND"
wait
res() { cat "$T/$1.result" 2>/dev/null || echo "? ? ?"; }
read -r w c rss <<<"$(res always)"
# X11: each present also brings an X event or two.
x=1
[ "$HX_BACKEND" = x11 ] && x=3
check "always, no seconds: at most 2 wake-ups per minute ($w), CPU $c ticks, RSS $((rss / 1024)) MB" \
    bash -c "[ '$w' -le $(((SECS / 60 * 2 + 2) * x)) ]"
read -r w c _ <<<"$(res seconds)"
check "seconds shown: about one wake-up per second ($w in $SECS s; X11 adds one per present)" \
    bash -c "[ '$w' -ge $((SECS - 3)) ] && [ '$w' -le $((SECS * (x + 1))) ]"
check "  ... CPU stays negligible ($c ticks of $((SECS * 100)))" bash -c "[ '$c' -le $((SECS / 6)) ]"
read -r w c _ <<<"$(res paused)"
expect "paused (hide): no wake-ups at all" "$w" 0
read -r w c _ <<<"$(res interval)"
n=$((SECS / 20 + 1))
check "interval 20s/3s: a few wake-ups per appearance ($w for ~$n appearances)" \
    bash -c "[ '$w' -ge $((n - 1)) ] && [ '$w' -le $((n * 6 * x)) ]"
read -r w c _ <<<"$(res analog)"
check "analog without second hand: at most 2 wake-ups per minute ($w)" bash -c "[ '$w' -le $(((SECS / 60 * 2 + 2) * x)) ]"
read -r _ _ rss <<<"$(res always)"
check "RSS of an idle daemon within the 12 MB target ($((rss / 1024)).$((rss % 1024 * 10 / 1024)) MB) [BUG-15]" \
    test "${rss:-99999}" -le 12288

summary
