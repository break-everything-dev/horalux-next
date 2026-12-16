#!/usr/bin/env bash
# The system time zone changes while the clock runs (`timedatectl
# set-timezone` replaces /etc/localtime): the clock shows the new local time
# within about a second, without waiting for its next minute tick.
#
# The change happens in a private mount namespace over a copy of /etc, so the
# machine's real time zone is never touched.
#
# Usage: tests/e2e/timezone.sh               (needs root for unshare -m, and a display)
# Needs: unshare, Xvfb, ImageMagick; the release binary.
. "$(dirname "$0")/lib.sh"
need_display Xvfb xdpyinfo convert import unshare
need_bins
[ "$(id -u)" = 0 ] || skip_all "needs root for a private mount namespace"
unshare -m true 2>/dev/null || skip_all "unshare -m is not permitted here"
start_xvfb 640x240
hx_env tz
printf '[position]\nanchor = "top-left"\noffset = [10, 10]\n[appearance]\nscale = 2\n[clock]\ntimezone = "local"\n' >"$CFG"
mkdir -p "$T/etc"
cp -a /etc/. "$T/etc/" 2>/dev/null
unset TZ
cat >"$T/inner.sh" <<'EOF'
set -u
mount --bind "$T/etc" /etc || exit 9
ln -sf /usr/share/zoneinfo/Etc/UTC /etc/localtime
"$HX" daemon >"$T/d.log" 2>&1 &
P=$!
for _ in $(seq 1 50); do "$HX" status >/dev/null 2>&1 && break; sleep 0.1; done
# Stay clear of the minute tick, which would repaint anyway.
while s=$(date +%-S); [ "$s" -lt 2 ] || [ "$s" -gt 50 ]; do sleep 1; done
sleep 1
import -window root -crop 320x140+0+0 "$T/utc.png"
ln -sf /usr/share/zoneinfo/Australia/Darwin /etc/localtime.new && mv -f /etc/localtime.new /etc/localtime
sleep 2
import -window root -crop 320x140+0+0 "$T/darwin.png"
ln -sf /usr/share/zoneinfo/Etc/UTC /etc/localtime
sleep 2
import -window root -crop 320x140+0+0 "$T/utc2.png"
kill "$P"
wait "$P"
EOF
env T="$T" HX="$HX" unshare -m --propagation private bash "$T/inner.sh"
expect "the test ran in its namespace" "$?" 0
diff1=$(compare -metric AE "$T/utc.png" "$T/darwin.png" null: 2>&1 | cut -d' ' -f1)
diff2=$(compare -metric AE "$T/utc.png" "$T/utc2.png" null: 2>&1 | cut -d' ' -f1)
check "UTC -> Australia/Darwin: the clock changed within 2 s ($diff1 pixels differ)" bash -c "[ '${diff1:-0}' -gt 200 ]"
check "  ... and back to UTC: the same picture as before ($diff2 pixels differ)" bash -c "[ '${diff2:-1}' -lt 50 ]"
check "  ... the daemon logged the change" grep -q "time zone changed" "$T/d.log"

summary
