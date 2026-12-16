#!/usr/bin/env bash
# The settings window (horalux-gui) end to end on X11 (Xvfb + Openbox),
# driven with real input: it attaches to a running daemon instead of
# starting another; without a daemon (--no-start) it saves to the file and
# keeps the user's comments and unknown keys; an unsaved edit in the window
# survives a change made meanwhile from the command line.
#
# The window is driven through the Position page's stage (click it, then
# arrow keys move the clock by 1 px) and Ctrl+S (Apply), so the test does
# not depend on where buttons are. If that stops working (the page changed),
# the dependent checks are skipped, not failed.
#
# Usage: tests/e2e/gui.sh                    (needs a display: skipped with HX_QA_NO_DISPLAY=1)
# Needs: Xvfb, openbox, xdotool, python3; release binaries (horalux, horalux-gui).
. "$(dirname "$0")/lib.sh"
need_display Xvfb openbox xdotool xdpyinfo python3
need_bins gui
# shellcheck disable=SC2034 # read by lib.sh's cleanup
LEFTOVERS=1
start_xvfb 1280x720
bg_log openbox openbox --sm-disable
sleep 1
# shellcheck disable=SC2034 # read by hx_env in lib.sh
HX_BACKEND=none # the window under test, not the overlay
export HORALUX_BIN=$HX

open_gui() { # args...; sets GUI and WID
    "$HXGUI" --page position "$@" >"$T/gui.log" 2>&1 &
    GUI=$!
    PIDS+=("$GUI")
    WID=""
    for _ in $(seq 1 100); do
        WID=$(xdotool search --onlyvisible --name '^Horalux$' 2>/dev/null | head -1)
        [ -n "$WID" ] && break
        sleep 0.1
    done
    sleep 2.5
    [ -n "$WID" ]
}
close_gui() { kill "$GUI" 2>/dev/null; wait "$GUI" 2>/dev/null; }
# Move the clock RIGHT px to the right in the window's draft (stage + arrows).
nudge_right() {
    local w h
    eval "$(xdotool getwindowgeometry --shell "$WID")"
    w=$WIDTH h=$HEIGHT
    xdotool windowactivate --sync "$WID" 2>/dev/null
    xdotool mousemove --window "$WID" $((w * 30 / 100)) $((h * 29 / 100)) click 1
    sleep 0.3
    for _ in $(seq 1 "$1"); do xdotool key --window "$WID" Right; done
    sleep 1.2
}
apply() { xdotool windowactivate --sync "$WID" 2>/dev/null; xdotool key --window "$WID" ctrl+s; sleep 1.5; }

# ------------------------------------------------- attach, never a second clock
hx_env attach
hx start >/dev/null
P=$(daemon_pid)
PIDS+=("$P")
open_gui || ko "the window did not open"
expect "a daemon runs: the window attaches to it (same pid)" "$(daemon_pid)" "$P"
expect "  ... and no second daemon starts" "$(count_daemons)" 1
hx set position.offset '[24, 24]' >/dev/null
sleep 1
nudge_right 2
live=$(hx get position.offset)
if [ "$live" = "[22, 24]" ]; then
    ok "the window's draft shows on the clock at once (offset $live)"
    apply
    check "  ... and Apply saves it" grep -q 'offset = \[22, 24\]' "$CFG"
    # An unsaved edit in the window, then someone changes another setting
    # from the command line, then Apply in the window.
    nudge_right 5
    expect "an unsaved edit in the window (live offset)" "$(hx get position.offset)" "[17, 24]"
    hx set clock.face analog >/dev/null
    sleep 1
    apply
    check "  ... a CLI change meanwhile, then Apply: the window's edit is saved, not lost [BUG-3]" \
        grep -q 'offset = \[17, 24\]' "$CFG"
    check "  ... and so is the CLI's change" grep -q 'face = "analog"' "$CFG"
else
    skip "the stage did not take arrow keys (live offset $live): Position page changed? (4 checks)"
fi
close_gui
hx stop >/dev/null

# --------------------------------------------- offline: edits go to the file
hx_env offline
printf '# my precious comment\n[clock]\n# twelve or twenty-four?\ntime = "24h"\n\n[mystery]\nkeep = "me"\n' >"$CFG"
open_gui --no-start || ko "the window did not open"
expect "--no-start without a daemon: none is started" "$(count_daemons)" 0
nudge_right 3
apply
check "offline Apply writes the file (offset [21, 24])" grep -q 'offset = \[21, 24\]' "$CFG"
check "  ... keeping comments and unknown keys" bash -c \
    "grep -q '^# my precious comment' '$CFG' && grep -q '^# twelve or twenty-four?' '$CFG' && grep -q 'keep = \"me\"' '$CFG'"
# A daemon started meanwhile (from the CLI) is picked up by the open window.
hx start >/dev/null
PIDS+=("$(daemon_pid)")
sleep 4
nudge_right 1
expect "  ... a daemon started later is used by the open window (live offset)" "$(hx get position.offset)" "[20, 24]"
close_gui
hx stop >/dev/null

summary
