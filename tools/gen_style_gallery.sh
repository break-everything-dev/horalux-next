#!/bin/sh
# Regenerates the style assets of the documentation from the style files:
#
#   docs/_static/styles/<id>.png   one thumbnail per built-in style
#   docs/styles.md                 the gallery page
#   docs/_static/hero.png          the README hero image
#
# Run it after adding or changing a style in crates/horalux-core/styles/.
# Needs cargo, and Python 3 with numpy, scipy and Pillow. Also prints the
# legibility check (tools/stylelab.py) so a regression is easy to spot.
set -eu
cd "$(dirname "$0")/.."
root=$(pwd)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
cargo build --quiet --release --manifest-path tools/style-lab/Cargo.toml
lab="$CARGO_TARGET_DIR/release/style-lab"
out=out/lab
rm -rf "$out/gallery" "$out/hero"

"$lab" --out "$out/gallery" --anchor center --no-probe \
    --configs d-date,a-mini,b-plain,w-plain --scales 0.5,0.6,0.7,1.25
python3 tools/gallery.py thumbs "$out/gallery"

"$lab" --out "$out/hero" --anchor center --no-probe \
    --only glass,minimal,neon,led,synthwave,catppuccin,frost,vfd,classic,gradient \
    --configs d-date,d-hm,d-sec,a-clean,a-mini,b-bcd,w-sentence --scales 1,1.25,2.5
python3 tools/gallery.py hero "$out/hero"

if [ "${1:-}" != "--no-check" ]; then
    "$lab" --out "$out/check" >/dev/null
    python3 tools/stylelab.py check "$out/check"
fi
