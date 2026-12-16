#!/usr/bin/env bash
# Configuration robustness, headless: a file full of mistakes never stops the
# clock and each mistake is one readable warning; the file's layout survives
# saves (comments, unknown keys, dotted keys, inline tables, CRLF); absurd but
# accepted values render a whole clock within the renderer's size cap; `set`
# explains what is wrong with a value.
#
# Usage: tests/e2e/config-robustness.sh
# Needs: the release binary, python3, ImageMagick (identify/convert).
. "$(dirname "$0")/lib.sh"
need_bins
need python3 convert identify
# shellcheck disable=SC2034 # read by hx_env in lib.sh
HX_BACKEND=none
unset DISPLAY WAYLAND_DISPLAY

# ------------------------------------------------- a file full of mistakes
hx_env mistakes
cat >"$CFG" <<'EOF'
# mine
[clock]
face = "analgo"
seconds = "yes"
date = 5
timezone = "Mars/Olympus"
bogus = 1
[clock.analog]
size = 999999
[appearance]
style = "does-not-exist"
color = "#zzzzzz"
scale = 1e9
opacity = -3
[position]
anchor = "upstairs"
offset = [1, 2, 3]
[behavior]
mode = "sometimes"
every = "1ms"
duration = "-5s"
fade = "1y"
[unknown_section]
x = 1
EOF
hx start >/dev/null
PIDS+=("$(daemon_pid)")
check "a config full of mistakes: the clock still starts and shows" test "$(status_field visible)" = True
warnings=$(hx --json status | python3 -c "import json,sys; print(json.dumps(json.load(sys.stdin)['warnings']))")
n=$(python3 -c "import json,sys; print(len(json.loads(sys.argv[1])))" "$warnings")
check "  ... with a warning per mistake ($n)" test "$n" -ge 15
multi=$(python3 -c "import json,sys; print(sum('\n' in w for w in json.loads(sys.argv[1])))" "$warnings")
expect "  ... each warning is one line (no embedded newlines) [BUG-11]" "$multi" 0
internal=$(python3 -c "import json,sys; print(sum('untagged enum' in w for w in json.loads(sys.argv[1])))" "$warnings")
expect "  ... and none names internal types (\"untagged enum Raw\") [BUG-11]" "$internal" 0
check "  ... the file is left exactly as written" grep -q '^face = "analgo"$' "$CFG"
hx stop >/dev/null

# --------------------------------------------- the file's layout survives
hx_env layout
printf '# top comment\r\nclock.face = "analog"   # dotted\r\nposition = { anchor = "bottom", offset = [1, 2] }\r\n\r\n[behavior]\r\n# keep me\r\nmode = "interval"\r\nfuture_key = "x"\r\n' >"$CFG"
hx start >/dev/null
PIDS+=("$(daemon_pid)")
hx set clock.seconds true >/dev/null 2>&1
hx set position.anchor top-left >/dev/null 2>&1
hx set behavior.mode always >/dev/null 2>&1
hx stop >/dev/null
check "saves keep comments" bash -c "grep -q '^# top comment' '$CFG' && grep -q '^# keep me' '$CFG' && grep -q '# dotted' '$CFG'"
check "  ... unknown keys" grep -q 'future_key = "x"' "$CFG"
check "  ... dotted keys and inline tables, edited in place" \
    bash -c "grep -q '^clock.face = \"analog\"' '$CFG' && grep -q 'position = { anchor = \"top-left\", offset = \\[1, 2\\] }' '$CFG'"
check "  ... a default value next to a comment stays (mode = \"always\" under # keep me)" \
    bash -c "grep -A1 '^# keep me' '$CFG' | grep -q 'mode = \"always\"'"
crlf=$(grep -c $'\r$' "$CFG")
check "  ... CRLF line endings are kept ($crlf CRLF lines) [BUG-9]" test "$crlf" -ge 6

# --------------------------------- accepted extremes stay whole, and capped
hx_env extremes
hx set appearance.scale 8 >/dev/null 2>&1
hx set clock.face analog >/dev/null 2>&1
hx set clock.analog.size 2048 >/dev/null 2>&1
hx preview --out "$HXE/analog.png" >/dev/null 2>&1
read -r w h <<<"$(identify -format '%w %h' "$HXE/analog.png")"
check "scale 8 + dial 2048 (both legal): frame within the 2048 px cap (${w}x$h) [BUG-2]" \
    bash -c "[ $w -le 2048 ] && [ $h -le 2048 ]"
# A clipped frame has opaque pixels on its border; a whole one fades out.
edge=$(convert "$HXE/analog.png" -alpha extract -crop "x1+0+$((h - 1))" -format '%[fx:maxima]' info:)
check "  ... and not cut off (bottom row max alpha $edge) [BUG-2]" python3 -c "import sys; sys.exit(0 if float('$edge') < 0.5 else 1)"
hx set clock.face digital >/dev/null 2>&1
hx set clock.custom '%A %d %B %Y %H:%M:%S %Z' >/dev/null 2>&1
hx preview --out "$HXE/long.png" >/dev/null 2>&1
read -r w h <<<"$(identify -format '%w %h' "$HXE/long.png")"
edge=$(convert "$HXE/long.png" -alpha extract -crop "1x+$((w - 1))+0" -format '%[fx:maxima]' info:)
check "scale 8 + a long line: within the cap (${w}x$h) and not cut off (right column alpha $edge) [BUG-2]" \
    python3 -c "import sys; sys.exit(0 if $w <= 2048 and float('$edge') < 0.5 else 1)"
hx set appearance.override.text.size 4000 >/dev/null 2>&1
hx set clock.custom '%H:%M' >/dev/null 2>&1
/usr/bin/time -f '%M' -o "$HXE/rss" "$HX" preview --out "$HXE/huge.png" >/dev/null 2>&1
rss=$(cat "$HXE/rss")
read -r w h <<<"$(identify -format '%w %h' "$HXE/huge.png")"
check "override text.size 4000 at scale 8: capped frame (${w}x$h), preview RSS $((rss / 1024)) MB [BUG-2]" \
    bash -c "[ $w -le 2048 ] && [ $h -le 2048 ] && [ $rss -lt 150000 ]"

# --------------------------------------------- set explains bad values
hx_env messages
msg() { { hx set "$1" "$2" >/dev/null; } 2>&1; } # stderr only
check "set position.offset '[99999999999, 0]' is refused" bash -c "! '$HX' set position.offset '[99999999999, 0]' >/dev/null 2>&1"
out=$(msg position.offset '[99999999999, 0]')
check "  ... with a message about the number, not 'invalid type: string' [BUG-10]" bash -c "! grep -q 'invalid type: string' <<<'$out'"
out=$(msg clock.analog.size -1)
check "set clock.analog.size -1: message about the range, not 'invalid type: string' [BUG-10]" \
    bash -c "! grep -q 'invalid type: string' <<<'$out'"
out=$(msg appearance.scale nan)
check "set appearance.scale nan: refused, not silently stored as 1.0 [BUG-10]" \
    bash -c "! '$HX' set appearance.scale nan >/dev/null 2>&1"
check "  ... with a message that says why" bash -c "grep -qi 'not a number' <<<'$out'"
check "set appearance.override.text.size abc: refused (wrong type for a style key) [BUG-10]" \
    bash -c "! '$HX' set appearance.override.text.size abc >/dev/null 2>&1"
# `set` now refuses a bad override, so write one by hand, as a user editing
# the file would, and check that `config check` reports it.
cp "$CFG" "$CFG.keep" 2>/dev/null || : >"$CFG.keep"
printf '\n[appearance.override.text]\nsize = "abc"\n' >>"$CFG"
check "config check names the failing override" bash -c "'$HX' config check 2>&1 | grep -q 'override'"
mv "$CFG.keep" "$CFG"

summary
