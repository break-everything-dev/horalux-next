#!/bin/sh
# Install (or uninstall) Horalux: both programs, the desktop entry, the icon,
# the AppStream metainfo, the man pages and shell completions.
#
#   scripts/install.sh                     build, then install into ~/.local
#   PREFIX=/usr/local scripts/install.sh   another prefix (sudo for system dirs)
#   scripts/install.sh --uninstall         remove what an install put there
#
# Options:
#   --prefix DIR     same as PREFIX=DIR (default: ~/.local)
#   --no-build       install what is already built in target/release
#   --systemd-unit   also install the systemd user unit into
#                    PREFIX/lib/systemd/user (for packages; users run
#                    `horalux autostart enable` instead)
#   --uninstall      remove the installed files (your settings stay)
#   --purge          with --uninstall: also delete the clock's log and the
#                    settings window's preferences (settings and styles stay)
#   -h, --help       this text
#
# Packagers: DESTDIR=/tmp/pkg PREFIX=/usr scripts/install.sh --no-build
# --systemd-unit stages everything under DESTDIR (PREFIX is required then).
set -eu
# No pathname expansion anywhere: paths may hold any character.
set -f

APP_ID=io.github.break_everything_dev.horalux
ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
PREFIX_GIVEN=${PREFIX:+yes}
PREFIX=${PREFIX:-$HOME/.local}
DESTDIR=${DESTDIR:-}
BUILD=1
UNIT=0
MODE=install
PURGE=0

# The comment block at the top of this file, up to the first line of code.
usage() { awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; }

while [ $# -gt 0 ]; do
    case $1 in
        --prefix) [ $# -ge 2 ] || { echo "--prefix needs a directory" >&2; exit 2; }; PREFIX=$2; PREFIX_GIVEN=yes; shift ;;
        --prefix=*) PREFIX=${1#--prefix=}; PREFIX_GIVEN=yes ;;
        --no-build) BUILD=0 ;;
        --systemd-unit) UNIT=1 ;;
        --uninstall) MODE=uninstall ;;
        --purge) PURGE=1 ;;
        -h | --help) usage; exit 0 ;;
        *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done

case $PREFIX in
    /*) ;;
    *) echo "PREFIX must be an absolute path (got '$PREFIX')" >&2; exit 2 ;;
esac
if [ -n "$DESTDIR" ] && [ -z "$PREFIX_GIVEN" ]; then
    # Staging for a package into ~/.local of whoever builds it is never right.
    echo "DESTDIR needs PREFIX too (for example DESTDIR=$DESTDIR PREFIX=/usr)" >&2
    exit 2
fi
if [ "$UNIT" = 1 ]; then
    case $PREFIX in
        *[\ \"\\%\$]*) echo "the systemd unit needs a PREFIX without spaces, quotes, \\, % or \$" >&2; exit 2 ;;
    esac
fi

BIN=$DESTDIR$PREFIX/bin
SHARE=$DESTDIR$PREFIX/share
MAN=$SHARE/man/man1
LICENSES=$SHARE/licenses/horalux
UNIT_FILE=$DESTDIR$PREFIX/lib/systemd/user/horalux.service

# Every file an install puts in place, one per line (never word-split).
installed_files() {
    printf '%s\n' \
        "$BIN/horalux" \
        "$BIN/horalux-gui" \
        "$SHARE/applications/$APP_ID.desktop" \
        "$SHARE/icons/hicolor/scalable/apps/$APP_ID.svg" \
        "$SHARE/icons/hicolor/128x128/apps/$APP_ID.png" \
        "$SHARE/metainfo/$APP_ID.metainfo.xml" \
        "$SHARE/bash-completion/completions/horalux" \
        "$SHARE/zsh/site-functions/_horalux" \
        "$SHARE/fish/vendor_completions.d/horalux.fish" \
        "$LICENSES/LICENSE" \
        "$LICENSES/THIRD_PARTY.md" \
        "$LICENSES/LICENSE-Inter.txt" \
        "$LICENSES/OFL-DM-Sans-DM-Mono.txt" \
        "$UNIT_FILE"
}

# The installed programs as the desktop entry should run them: by name for
# system prefixes (on every PATH), else by absolute path, quoted per the
# desktop entry spec, so a ~/.local install works where ~/.local/bin is not
# on the session's PATH. A path the spec cannot quote simply stays a name.
exec_name() {
    case $PREFIX in
        /usr | /usr/local) printf '%s' "$1" ;;
        *[\"\`\$\\%]*) printf '%s' "$1" ;;
        *' '*) printf '"%s"' "$PREFIX/bin/$1" ;;
        *) printf '%s' "$PREFIX/bin/$1" ;;
    esac
}

# `sed` replacement text for a literal string (escape \, & and the |
# delimiter).
sed_escape() {
    printf '%s' "$1" | sed 's/[\\&|]/\\&/g'
}

refresh_caches() {
    [ -n "$DESTDIR" ] && return 0
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database -q "$SHARE/applications" 2>/dev/null || true
    fi
    # Only where a cache exists (system prefixes): a user-level cache is
    # not needed and would only go stale.
    if [ -e "$SHARE/icons/hicolor/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t "$SHARE/icons/hicolor" 2>/dev/null || true
    fi
}

# The XDG folder in $1 if it holds an absolute path, else ~/$2 (as the
# programs resolve it).
xdg_dir() {
    case $1 in
        /*) printf '%s' "$1" ;;
        *) printf '%s' "$HOME/$2" ;;
    esac
}

if [ "$PURGE" = 1 ] && [ "$MODE" != uninstall ]; then
    echo "--purge goes with --uninstall (see --help)" >&2
    exit 2
fi

if [ "$MODE" = uninstall ]; then
    # Removing a copy for every user (as root, or outside your home): the
    # per-user autostart files and running clocks belong to each user.
    SHARED=0
    [ "$(id -u)" = 0 ] && SHARED=1
    case $PREFIX/ in
        "${HOME:-/nonexistent}"/*) ;;
        *) SHARED=1 ;;
    esac
    if [ -z "$DESTDIR" ] && [ "$(id -u)" != 0 ] && [ -x "$BIN/horalux" ]; then
        # Your own autostart would point at the program that is about to go.
        "$BIN/horalux" --quiet autostart disable >/dev/null 2>&1 || true
        "$BIN/horalux" --quiet stop >/dev/null 2>&1 || true
    fi
    installed_files | while IFS= read -r f; do
        if [ -e "$f" ]; then
            rm -f -- "$f"
            echo "removed $f"
        fi
    done
    # The man pages are many (one per subcommand); globbing only here.
    set +f
    for f in "$MAN"/horalux.1 "$MAN"/horalux-*.1; do
        if [ -e "$f" ]; then rm -f -- "$f"; fi
    done
    set -f
    echo "removed the man pages from $MAN"
    rmdir -- "$LICENSES" 2>/dev/null || true
    refresh_caches
    [ -n "$DESTDIR" ] && exit 0
    if [ "$SHARED" = 1 ]; then
        echo "Removed Horalux from $PREFIX. Each user's own files are not touched:"
        echo "  - anyone who turned on start at login still has ~/.config/systemd/user/horalux.service"
        echo "    or ~/.config/autostart/horalux.desktop, which now points at a program that is gone;"
        echo "    remove it with: systemctl --user disable horalux.service, then delete those two files"
        echo "  - a clock that is running keeps running until its user logs out"
        echo "  - settings, styles, log and window state in each home folder stay"
        echo "    (~/.config/horalux, ~/.local/share/horalux, ~/.local/state/horalux)"
        echo "Next time, have each user run 'horalux autostart disable' and 'horalux stop' first."
        exit 0
    fi
    STATE=$(xdg_dir "${XDG_STATE_HOME:-}" .local/state)/horalux
    if [ "$PURGE" = 1 ]; then
        for f in "$STATE/daemon.log" "$STATE/daemon.log.old" "$STATE/gui.toml"; do
            if [ -e "$f" ]; then rm -f -- "$f" && echo "removed $f"; fi
        done
        rmdir -- "$STATE" 2>/dev/null || true
    fi
    echo "Horalux is uninstalled. What stays, if it exists (delete it to remove everything):"
    CONFIG_DIR=$(xdg_dir "${XDG_CONFIG_HOME:-}" .config)/horalux
    if [ -n "${HORALUX_CONFIG:-}" ]; then CONFIG_DIR=$(dirname -- "$HORALUX_CONFIG"); fi
    STYLES=$(xdg_dir "${XDG_DATA_HOME:-}" .local/share)/horalux/styles
    [ -e "$CONFIG_DIR" ] && echo "  your settings:          $CONFIG_DIR"
    [ -e "$STYLES" ] && echo "  your styles:            $STYLES"
    [ -e "$STATE" ] && echo "  log and window state:   $STATE   (--purge removes it)"
    BUILT=${CARGO_TARGET_DIR:-$ROOT/target}
    [ -e "$BUILT" ] && echo "  the build folder:       $BUILT   (and Cargo's download cache in ~/.cargo)"
    echo "Folders the installer made under $PREFIX stay if they are now empty; see docs/installation.md."
    exit 0
fi

TARGET=${CARGO_TARGET_DIR:-$ROOT/target}/release
if [ "$BUILD" = 1 ]; then
    if [ "$(id -u)" = 0 ]; then
        echo "Do not build as root: run 'cargo build --release' as yourself, then" >&2
        echo "  sudo PREFIX=$PREFIX $0 --no-build" >&2
        exit 1
    fi
    if ! command -v cargo >/dev/null 2>&1; then
        echo "cargo was not found. Install Rust 1.95 or newer (your distribution's rust and cargo" >&2
        echo "packages, or https://rustup.rs), open a new terminal so cargo is on your PATH, and" >&2
        echo "run this script again." >&2
        exit 1
    fi
    echo "Building Horalux. The first build downloads its Rust dependencies from crates.io"
    echo "(docs/installation.md says how to build without a connection)."
    # Two builds on purpose: cargo unifies features across the packages of one
    # build, and the GUI's windowing needs the system libwayland. Built alone,
    # the daemon keeps its pure-Rust Wayland client and no extra libraries.
    (cd "$ROOT" && cargo build --release --locked -p horalux && cargo build --release --locked -p horalux-gui)
fi
[ -x "$TARGET/horalux" ] || { echo "$TARGET/horalux is missing: build it first (cargo build --release)" >&2; exit 1; }

install -Dm755 "$TARGET/horalux" "$BIN/horalux"
if [ -x "$TARGET/horalux-gui" ]; then
    install -Dm755 "$TARGET/horalux-gui" "$BIN/horalux-gui"
else
    echo "note: $TARGET/horalux-gui is missing; the settings window is not installed" >&2
fi
mkdir -p "$SHARE/applications"
sed -e "s|^Exec=horalux-gui|Exec=$(sed_escape "$(exec_name horalux-gui)")|" \
    -e "s|^Exec=horalux |Exec=$(sed_escape "$(exec_name horalux)") |" \
    "$ROOT/dist/$APP_ID.desktop" >"$SHARE/applications/$APP_ID.desktop"
chmod 644 "$SHARE/applications/$APP_ID.desktop"
install -Dm644 "$ROOT/dist/$APP_ID.svg" "$SHARE/icons/hicolor/scalable/apps/$APP_ID.svg"
install -Dm644 "$ROOT/dist/$APP_ID.png" "$SHARE/icons/hicolor/128x128/apps/$APP_ID.png"
install -Dm644 "$ROOT/dist/$APP_ID.metainfo.xml" "$SHARE/metainfo/$APP_ID.metainfo.xml"
# The licences travel with the programs: MIT for the code, OFL-1.1 for the
# fonts compiled into both programs.
install -Dm644 "$ROOT/LICENSE" "$LICENSES/LICENSE"
install -Dm644 "$ROOT/THIRD_PARTY.md" "$LICENSES/THIRD_PARTY.md"
install -Dm644 "$ROOT/crates/horalux-render/assets/fonts/LICENSE-Inter.txt" "$LICENSES/LICENSE-Inter.txt"
install -Dm644 "$ROOT/crates/horalux-gui/assets/fonts/OFL.txt" "$LICENSES/OFL-DM-Sans-DM-Mono.txt"
if [ "$UNIT" = 1 ]; then
    mkdir -p "$(dirname -- "$UNIT_FILE")"
    sed "s|@HORALUX_BIN@|$(sed_escape "$PREFIX/bin/horalux")|g" "$ROOT/dist/horalux.service" >"$UNIT_FILE"
    chmod 644 "$UNIT_FILE"
fi

# Man pages and completions come from the program itself.
mkdir -p "$MAN"
"$TARGET/horalux" --quiet man --out "$MAN"
mkdir -p "$SHARE/bash-completion/completions" "$SHARE/zsh/site-functions" "$SHARE/fish/vendor_completions.d"
"$TARGET/horalux" completions bash >"$SHARE/bash-completion/completions/horalux"
"$TARGET/horalux" completions zsh >"$SHARE/zsh/site-functions/_horalux"
"$TARGET/horalux" completions fish >"$SHARE/fish/vendor_completions.d/horalux.fish"
refresh_caches

echo "Installed Horalux into $DESTDIR$PREFIX."

# An update keeps autostart in step: if `horalux autostart enable` wrote a
# user unit for this very program and it is enabled, write it again from the
# new version. (Without a reachable user manager `enable` would fall back to
# an XDG entry, so that case is left alone.)
USER_UNIT=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/horalux.service
AUTOSTART_ON=0
if [ -z "$DESTDIR" ] && [ "$(id -u)" -ne 0 ] && [ -f "$USER_UNIT" ] &&
    grep -qxF "ExecStart=$BIN/horalux daemon" "$USER_UNIT" &&
    systemctl --user is-enabled --quiet horalux.service 2>/dev/null; then
    if "$BIN/horalux" --quiet autostart enable --no-start >/dev/null 2>&1; then
        AUTOSTART_ON=1
        echo "Updated autostart ($USER_UNIT). 'horalux restart' runs the new version now."
    else
        echo "note: could not update $USER_UNIT; run 'horalux autostart enable'" >&2
    fi
fi
if [ -z "$DESTDIR" ]; then
    case ":$PATH:" in
        *":$PREFIX/bin:"*) ;;
        *) echo "note: $PREFIX/bin is not in your PATH; add it (for example in ~/.profile)." ;;
    esac
    if [ "$AUTOSTART_ON" = 1 ]; then
        echo "Next: horalux restart      (run the new version now)"
    else
        echo "Next: horalux start        (show the clock now)"
        echo "      horalux autostart enable   (start it with every login)"
    fi
    echo "      horalux gui          (settings window; also in your application menu)"
fi
