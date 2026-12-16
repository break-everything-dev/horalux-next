# shellcheck shell=bash
# Checks of the real on-screen clock shared by the display tests (sourced
# after lib.sh). The caller provides:
#   shot FILE            screenshot of the whole session
#   click X Y            one left click at session coordinates
#   SW SH                session size in logical px (scale 1)
#   start_logger ARGS    a window that logs clicks into $LOGGER_LOG, covering
#                        the session (ARGS: "fullscreen" for a full-screen one);
#                        sets LOGGER (its pid)
#   BGC                  background colour (rrggbb) of the empty session
#   DAEMON_ENV           extra `env` arguments for a foreground daemon (or empty)

# All nine anchors at offset (40, 30): the visible clock (the glass panel,
# not its shadow) sits exactly 40 / 30 px from the anchored edges.
check_anchors() { # label
    local a x y bb w h
    hx style set glass >/dev/null
    hx set appearance.scale 1 >/dev/null
    hx position top-left --offset 40,30 >/dev/null
    sleep 1
    shot "$T/anchor-top-left.png"
    bb=$(nonbg_bbox "$T/anchor-top-left.png" "$BGC")
    w=${bb%%x*} h=${bb#*x} h=${h%%+*}
    expect "$1: top-left +40+30, the panel's edge is at the offset" "${bb#*+}" "40+30"
    for a in $ANCHORS; do
        [ "$a" = top-left ] && continue
        hx position "$a" --offset 40,30 >/dev/null
        sleep 0.8
        shot "$T/anchor-$a.png"
        read -r x y <<<"$(expected_pos "$a" 40 30 "$w" "$h" "$SW" "$SH")"
        expect "$1: $a +40+30" "$(nonbg_bbox "$T/anchor-$a.png" "$BGC")" "${w}x$h+$x+$y"
    done
}

# Three clicks on a big centred clock reach the window underneath.
clicks_through() { # label
    local b
    b=$(xclicks "$LOGGER_LOG")
    click $((SW / 2)) $((SH / 2))
    click $((SW / 2 - 80)) $((SH / 2 - 10))
    click $((SW / 2 + 60)) $((SH / 2 + 10))
    expect "$1: clicks on the clock reach the window underneath" $(($(xclicks "$LOGGER_LOG") - b)) 3
}

# Click-through however the daemon was started: `horalux start`, a
# foreground `horalux daemon` (what systemd runs) and by the settings window.
check_click_through() { # label
    local fg gui b
    hx position center --offset 0,0 >/dev/null
    hx set appearance.scale 3 >/dev/null
    start_logger
    sleep 1.5
    b=$(xclicks "$LOGGER_LOG")
    click 20 $((SH - 20))
    expect "$1: sanity: a click beside the clock reaches the window" $(($(xclicks "$LOGGER_LOG") - b)) 1
    hx start >/dev/null
    sleep 1
    clicks_through "$1, started by \`horalux start\`"
    hx stop >/dev/null
    env ${DAEMON_ENV:-} "$HX" daemon >"$T/fg-daemon.log" 2>&1 &
    fg=$!
    PIDS+=("$fg")
    wait_daemon
    sleep 1
    clicks_through "$1, foreground \`horalux daemon\` (systemd)"
    kill "$fg"
    wait "$fg" 2>/dev/null
    if [ -x "$HXGUI" ]; then
        # The settings window opens at the left or in the middle; the clock
        # goes to the right edge, which it leaves free.
        hx set appearance.scale 0.5 >/dev/null
        hx position right --offset 4,0 >/dev/null
        env ${DAEMON_ENV:-} HORALUX_BIN="$HX" "$HXGUI" >"$T/gui.log" 2>&1 &
        gui=$!
        PIDS+=("$gui")
        wait_daemon
        sleep 3
        b=$(xclicks "$LOGGER_LOG")
        click $((SW - 40)) $((SH / 2))
        click $((SW - 30)) $((SH / 2 - 4))
        click $((SW - 50)) $((SH / 2 + 4))
        expect "$1, started by the settings window: clicks reach the window underneath" \
            $(($(xclicks "$LOGGER_LOG") - b)) 3
        expect "  ... and there is exactly one daemon" "$(count_daemons)" 1
        kill "$gui"
        wait "$gui" 2>/dev/null
        hx stop >/dev/null
    else
        skip "$1: started by the settings window (no horalux-gui)"
    fi
    kill "$LOGGER" 2>/dev/null
    wait "$LOGGER" 2>/dev/null
}

# position.over_fullscreen, changed while the clock is shown, takes effect at
# once (not at the next minute tick, not only after a restart).
check_over_fullscreen() { # label [bug tag]
    local px
    hx position center --offset 0,0 >/dev/null
    hx set appearance.scale 3 >/dev/null
    hx set position.over_fullscreen true >/dev/null
    hx start >/dev/null
    # Stay clear of the minute tick, which would hide a missing commit.
    while s=$(date +%-S); [ "$s" -lt 2 ] || [ "$s" -gt 40 ]; do sleep 1; done
    start_logger fullscreen
    sleep 2
    shot "$T/fs-over.png"
    px=$(pixel "$T/fs-over.png" $((SW / 2)) $((SH / 2)))
    check "$1: over_fullscreen = true: the clock is above a full-screen window ($px)" not_near "$px" 336699 6
    hx set position.over_fullscreen false >/dev/null
    sleep 2
    shot "$T/fs-under.png"
    px=$(pixel "$T/fs-under.png" $((SW / 2)) $((SH / 2)))
    check "$1: set to false while shown: hidden under it within 2 s ($px) ${2:-}" near "$px" 336699 6
    hx set position.over_fullscreen true >/dev/null
    sleep 2
    shot "$T/fs-over2.png"
    px=$(pixel "$T/fs-over2.png" $((SW / 2)) $((SH / 2)))
    check "$1: and back to true: above it again within 2 s ($px) ${2:-}" not_near "$px" 336699 6
    kill "$LOGGER" 2>/dev/null
    wait "$LOGGER" 2>/dev/null
    hx stop >/dev/null
}
not_near() { ! near "$@"; }

# Interval mode on a real display: the surface exists only while shown.
check_interval() { # label  (needs x11_probe for the window count on X11)
    local seen=0 hidden=0 v
    hx position top-right --offset 24,24 >/dev/null
    hx set appearance.scale 1 >/dev/null
    hx mode interval --every 10s --for 2s --fade 0s >/dev/null
    hx start >/dev/null
    for _ in $(seq 1 24); do
        v=$(status_field visible)
        [ "$v" = True ] && seen=$((seen + 1))
        [ "$v" = False ] && hidden=$((hidden + 1))
        sleep 0.5
    done
    check "$1: interval 10s/2s: shown about a fifth of the time ($seen of 24 samples)" bash -c "[ $seen -ge 2 ] && [ $seen -le 9 ]"
    hx mode always >/dev/null
    hx stop >/dev/null
}
