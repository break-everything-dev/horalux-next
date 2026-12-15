#!/bin/sh
# Install (or uninstall) Horalux: both programs, the desktop entry, the icon,
# the AppStream metainfo, the man pages and shell completions.
#
#   scripts/install.sh                     build, then install into ~/.local
#   PREFIX=/usr/local scripts/install.sh   another prefix (sudo for system dirs)
#   scripts/install.sh --uninstall         remove what an install put there
#
# Options:
#   --prefix DIR   same as PREFIX=DIR (default: ~/.local)
#   --no-build     install what is already built in target/release
#   --uninstall    remove the installed files (your settings stay)
#   -h, --help     this text
#
# Packagers: DESTDIR=/tmp/pkg PREFIX=/usr scripts/install.sh --no-build
# stages everything under DESTDIR; the systemd user unit can then be
# generated from dist/horalux.service (replace @HORALUX_BIN@).
set -eu

APP_ID=io.github.break_everything_dev.horalux
ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
PREFIX=${PREFIX:-$HOME/.local}
DESTDIR=${DESTDIR:-}
BUILD=1
MODE=install

usage() { sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case $1 in
        --prefix) [ $# -ge 2 ] || { echo "--prefix needs a directory" >&2; exit 2; }; PREFIX=$2; shift ;;
        --prefix=*) PREFIX=${1#--prefix=} ;;
        --no-build) BUILD=0 ;;
        --uninstall) MODE=uninstall ;;
        -h | --help) usage; exit 0 ;;
        *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done

BIN=$DESTDIR$PREFIX/bin
SHARE=$DESTDIR$PREFIX/share
MAN=$SHARE/man/man1
FILES="
$BIN/horalux
$BIN/horalux-gui
$SHARE/applications/$APP_ID.desktop
$SHARE/icons/hicolor/scalable/apps/$APP_ID.svg
$SHARE/metainfo/$APP_ID.metainfo.xml
$SHARE/bash-completion/completions/horalux
$SHARE/zsh/site-functions/_horalux
$SHARE/fish/vendor_completions.d/horalux.fish
"

refresh_caches() {
    [ -n "$DESTDIR" ] && return 0
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$SHARE/applications" 2>/dev/null || true
    # Only where a cache exists (system prefixes): a user-level cache is
    # not needed and would only go stale.
    if [ -e "$SHARE/icons/hicolor/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t "$SHARE/icons/hicolor" 2>/dev/null || true
    fi
}

if [ "$MODE" = uninstall ]; then
    if [ -z "$DESTDIR" ] && [ -x "$BIN/horalux" ]; then
        # Autostart would point at the program that is about to go.
        "$BIN/horalux" --quiet autostart disable >/dev/null 2>&1 || true
        "$BIN/horalux" --quiet stop >/dev/null 2>&1 || true
    fi
    for f in $FILES; do
        [ -e "$f" ] && rm -f "$f" && echo "removed $f"
    done
    for f in "$MAN"/horalux.1 "$MAN"/horalux-*.1; do
        [ -e "$f" ] && rm -f "$f"
    done
    echo "removed the man pages from $MAN"
    refresh_caches
    echo "Horalux is uninstalled. Your settings stay in ~/.config/horalux (delete it to forget them)."
    exit 0
fi

TARGET=${CARGO_TARGET_DIR:-$ROOT/target}/release
if [ "$BUILD" = 1 ]; then
    if [ "$(id -u)" = 0 ]; then
        echo "Do not build as root: run 'cargo build --release' as yourself, then" >&2
        echo "  sudo PREFIX=$PREFIX $0 --no-build" >&2
        exit 1
    fi
    (cd "$ROOT" && cargo build --release --locked -p horalux -p horalux-gui)
fi
[ -x "$TARGET/horalux" ] || { echo "$TARGET/horalux is missing: build it first (cargo build --release)" >&2; exit 1; }

install -Dm755 "$TARGET/horalux" "$BIN/horalux"
if [ -x "$TARGET/horalux-gui" ]; then
    install -Dm755 "$TARGET/horalux-gui" "$BIN/horalux-gui"
else
    echo "note: $TARGET/horalux-gui is missing; the settings window is not installed" >&2
fi
install -Dm644 "$ROOT/dist/$APP_ID.desktop" "$SHARE/applications/$APP_ID.desktop"
install -Dm644 "$ROOT/dist/$APP_ID.svg" "$SHARE/icons/hicolor/scalable/apps/$APP_ID.svg"
install -Dm644 "$ROOT/dist/$APP_ID.metainfo.xml" "$SHARE/metainfo/$APP_ID.metainfo.xml"

# Man pages and completions come from the program itself.
mkdir -p "$MAN"
"$TARGET/horalux" --quiet man --out "$MAN"
mkdir -p "$SHARE/bash-completion/completions" "$SHARE/zsh/site-functions" "$SHARE/fish/vendor_completions.d"
"$TARGET/horalux" completions bash >"$SHARE/bash-completion/completions/horalux"
"$TARGET/horalux" completions zsh >"$SHARE/zsh/site-functions/_horalux"
"$TARGET/horalux" completions fish >"$SHARE/fish/vendor_completions.d/horalux.fish"
refresh_caches

echo "Installed Horalux into $DESTDIR$PREFIX."
if [ -z "$DESTDIR" ]; then
    case ":$PATH:" in
        *":$PREFIX/bin:"*) ;;
        *) echo "note: $PREFIX/bin is not in your PATH; add it (for example in ~/.profile)." ;;
    esac
    echo "Next: horalux start        (show the clock now)"
    echo "      horalux autostart enable   (start it with every login)"
    echo "      horalux gui          (settings window; also in your application menu)"
fi
