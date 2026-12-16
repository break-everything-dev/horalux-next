#!/usr/bin/env bash
# Daemon robustness, headless (no display needed): single instance under a
# start race, a deleted socket, file-descriptor exhaustion, signals with a
# broken config, exit statuses, unsaved settings when the file is read-only.
#
# Usage: tests/e2e/daemon-robustness.sh
# Needs: the release binary, python3; setpriv (for the read-only check).
. "$(dirname "$0")/lib.sh"
need_bins
need python3
# shellcheck disable=SC2034 # read by hx_env in lib.sh
HX_BACKEND=none
unset DISPLAY WAYLAND_DISPLAY

# ----------------------------------------------------- single instance
hx_env race
for i in 1 2 3 4 5 6; do (hx daemon >"$HXE/d$i.log" 2>&1; echo "$?" >"$HXE/d$i.exit") & done
for i in 1 2 3 4 5 6; do (hx start >"$HXE/s$i.log" 2>&1; echo "$?" >"$HXE/s$i.exit") & done
sleep 3
P=$(daemon_pid)
PIDS+=("$P")
running=$(count_daemons)
expect "six daemons and six starts at once: exactly one daemon runs" "$running" 1
exits=$(cat "$HXE"/d*.exit 2>/dev/null | sort | uniq -c | awk '{printf "%s×%s ", $1, $2}')
expect "  ... the five losers exit 0" "$exits" "5×0 "
check "  ... every start succeeds" bash -c "! grep -qv '^0$' $HXE/s*.exit"
hx stop >/dev/null

# ------------------------------------------------------- deleted socket
# BUG-4: a daemon whose socket was deleted keeps the lock (and the clock on
# screen) but nobody can reach it: status says "not running", start waits
# 8 s and fails, stop cannot stop it.
hx_env sock
hx start >/dev/null
P=$(daemon_pid)
PIDS+=("$P")
rm -f "$SOCK"
sleep 1
out=$(hx status 2>&1)
code=$?
check "socket deleted: status does not claim the clock is stopped while daemon $P holds the lock [BUG-4]" \
    bash -c "[ $code -ne 3 ] || grep -q '$P' <<<'$out'"
start=$(date +%s)
hx start >/dev/null 2>&1
took=$(($(date +%s) - start))
check "  ... start does not hang for the full timeout (${took} s) [BUG-4]" test "$took" -lt 5
hx stop >/dev/null 2>&1
sleep 0.5
# A zombie (exited, not yet reaped: PID 1 in a container may never reap it)
# counts as stopped.
check "  ... stop stops it [BUG-4]" bash -c "! kill -0 $P 2>/dev/null || grep -q '^Z' <(ps -o stat= -p $P)"
kill "$P" 2>/dev/null

# ------------------------------------------------ fd exhaustion (EMFILE)
# BUG-1: when accept() itself fails with EMFILE the daemon spins at 100 % CPU
# (level-triggered listener) and logs a warning per attempt: about half a
# million lines a second. Each client costs 3 descriptors, so whether
# accept() or a later dup fails depends on the count: three consecutive
# limits cover both.
cat >"$T/hold.py" <<'EOF'
import socket, sys, time
socks = []
for _ in range(60):
    s = socket.socket(socket.AF_UNIX)
    try:
        s.connect(sys.argv[1])
    except OSError:
        break
    socks.append(s)
time.sleep(float(sys.argv[2]))
EOF
worst_ticks=0 worst_lines=0 answered=yes
for limit in 40 41 42; do
    hx_env "emfile$limit"
    (ulimit -n "$limit" && exec "$HX" daemon >"$HXE/d.log" 2>&1) &
    P=$!
    PIDS+=("$P")
    wait_daemon
    python3 -I "$T/hold.py" "$SOCK" 3 &
    HOLD=$!
    PIDS+=("$HOLD")
    sleep 1
    t0=$(cpu_ticks "$P")
    sleep 1.5
    t1=$(cpu_ticks "$P")
    lines=$(wc -l <"$HXE/d.log")
    [ $((t1 - t0)) -gt "$worst_ticks" ] && worst_ticks=$((t1 - t0))
    [ "$lines" -gt "$worst_lines" ] && worst_lines=$lines
    wait "$HOLD" 2>/dev/null
    sleep 0.5
    wait_daemon || answered=no
    kill "$P" 2>/dev/null
    wait "$P" 2>/dev/null
    : >"$HXE/d.log" # can be huge
done
check "descriptors exhausted by idle clients: CPU stays low (worst $worst_ticks ticks in 1.5 s) [BUG-1]" \
    test "$worst_ticks" -lt 20
check "  ... and the log does not flood (worst $worst_lines lines) [BUG-1]" test "$worst_lines" -lt 500
expect "  ... the daemon answers again once the clients are gone" "$answered" yes

# -------------------------------------------------- signals, bad config
hx_env sig
"$HX" daemon >"$HXE/d.log" 2>&1 &
P=$!
PIDS+=("$P")
wait_daemon
hx set clock.face word >/dev/null
printf '[clock\nface = \n' >"$CFG"
kill -HUP "$P"
sleep 0.5
check "SIGHUP with a broken file: the daemon keeps running" kill -0 "$P"
expect "  ... and keeps its settings" "$(hx get clock.face)" word
kill -TERM "$P"
wait "$P"
expect "SIGTERM: exit status" "$?" 0
check "  ... socket removed" test ! -e "$SOCK"

# ------------------------------------------------------ exit statuses
hx_env exits
HORALUX_BACKEND=bogus hx daemon >/dev/null 2>&1
code=$?
# 75 makes systemd restart it five times; a typo is not temporary.
check "unknown --backend is a configuration error (78 or 2), not 75 [BUG-7] (got $code)" \
    bash -c "[ $code -eq 78 ] || [ $code -eq 2 ]"
HORALUX_BACKEND=auto hx daemon >/dev/null 2>&1
expect "no display at all: exit status" "$?" 75
mkdir -p "$SOCK" && chmod 700 "$HORALUX_RUNTIME_DIR"
hx daemon >/dev/null 2>&1
expect "a directory where the socket should be: exit status" "$?" 78

# ----------------------------------------- settings that cannot be saved
# BUG-6: when the daemon cannot write the file, `set` and `stop` report
# success and the change is silently lost at exit.
if command -v setpriv >/dev/null && [ "$(id -u)" = 0 ]; then
    hx_env readonly
    chown -R 65534:65534 "$HXE"
    chmod 755 "$T"
    nb() { setpriv --reuid=65534 --regid=65534 --clear-groups env "HOME=$HOME" "XDG_CONFIG_HOME=$XDG_CONFIG_HOME" \
        "XDG_DATA_HOME=$XDG_DATA_HOME" "XDG_STATE_HOME=$XDG_STATE_HOME" "HORALUX_RUNTIME_DIR=$HORALUX_RUNTIME_DIR" \
        HORALUX_BACKEND=none HORALUX_NO_SYSTEMD=1 NO_COLOR=1 "$HX" "$@"; }
    nb set clock.face analog >/dev/null
    chmod 444 "$CFG"
    chmod 555 "$(dirname "$CFG")"
    nb start >/dev/null
    PIDS+=("$(daemon_pid)")
    out=$(nb set clock.seconds true 2>&1; sleep 1; nb set clock.date iso 2>&1; nb stop 2>&1)
    check "read-only config: the CLI says the change could not be saved [BUG-6]" \
        grep -qi "cannot save\|not saved\|permission" <<<"$out"
    chmod 755 "$(dirname "$CFG")"
    chmod 644 "$CFG"
else
    skip "read-only config (needs root and setpriv to drop privileges)"
fi

summary
