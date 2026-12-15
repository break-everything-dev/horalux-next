#!/usr/bin/env bash
# Run every end-to-end test in tests/e2e and summarise.
#
#   tests/e2e/run-all.sh                 all of them (about 10 minutes)
#   tests/e2e/run-all.sh sway gui        only these (names without .sh)
#   HX_QA_NO_DISPLAY=1 tests/e2e/run-all.sh
#                                        only the headless ones (CI without a
#                                        display: the others report SKIP)
#
# Build first:
#   cargo build --release -p horalux -p horalux-gui
#   cargo build -p horalux-platform --examples
#
# Each test prints PASS/FAIL/SKIP lines; checks tagged [BUG-N] reproduce an
# open bug from docs/dev/qa-report.md and fail until it is fixed. Exit status:
# 0 when every test passed or was skipped, 1 otherwise.
set -u
DIR=$(cd "$(dirname "$0")" && pwd)
# Headless first, then the display tests.
ALL="config-robustness daemon-robustness wakeups x11-openbox kwin-x11 sway kwin-wayland gui timezone"
TESTS=${*:-$ALL}
declare -A RESULT
failed=0
for t in $TESTS; do
    echo "################ $t"
    bash "$DIR/$t.sh"
    case $? in
        0) RESULT[$t]=pass ;;
        77) RESULT[$t]=skip ;;
        *) RESULT[$t]=FAIL; failed=1 ;;
    esac
done
echo
echo "################ summary"
for t in $TESTS; do printf '  %-20s %s\n' "$t" "${RESULT[$t]}"; done
exit $failed
