#!/bin/sh
# Check (or update) the GitHub Actions that the workflows pin by commit.
#
#   scripts/pin-actions.sh           list each pinned action and its newest version
#   scripts/pin-actions.sh --write   move each pin to that version's commit
#
# A pin is `uses: owner/repo@<commit> # vX.Y.Z`: the commit is what runs, the
# comment says which release it is. An action followed by branch instead
# (`# master`, for dtolnay/rust-toolchain, whose toolchain is chosen with
# `with: toolchain:`) moves to that branch's newest commit. Updates stay
# within the same major version; a new major version is changed by hand,
# after reading its release notes. Needs only git (anonymous reads) and GNU
# sort.
set -eu

ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
WRITE=0
case ${1:-} in
    --write) WRITE=1 ;;
    "") ;;
    *) echo "usage: $0 [--write]" >&2; exit 2 ;;
esac

grep -ho 'uses: [A-Za-z0-9_.-]*/[A-Za-z0-9_./-]*@[0-9a-f]\{40\} # [A-Za-z0-9_.-]*' \
    "$ROOT"/.github/workflows/*.yml | sort -u | while read -r _ pin _ version; do
    repo=${pin%@*}
    sha=${pin#*@}
    refs=$(git ls-remote "https://github.com/$repo") || { echo "$repo: cannot read" >&2; continue; }
    case $version in
        v[0-9]*)
            major=${version%%.*}
            # Newest vMAJOR.x.y tag; the peeled (^{}) line is the commit.
            newest=$(printf '%s\n' "$refs" | awk -v m="refs/tags/$major." 'index($2, m) == 1 { sub("refs/tags/", "", $2); sub(/\^\{\}$/, "", $2); print $2 }' |
                grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -uV | tail -n 1)
            [ -n "$newest" ] || { echo "$repo: no $major.x.y tag" >&2; continue; }
            new=$(printf '%s\n' "$refs" | awk -v t="refs/tags/$newest^{}" '$2 == t { print $1 }')
            [ -n "$new" ] || new=$(printf '%s\n' "$refs" | awk -v t="refs/tags/$newest" '$2 == t { print $1 }')
            ;;
        *)
            newest=$version
            new=$(printf '%s\n' "$refs" | awk -v h="refs/heads/$version" '$2 == h { print $1 }')
            ;;
    esac
    if [ "$new" = "$sha" ]; then
        echo "$repo $version: up to date"
        continue
    fi
    echo "$repo $version -> $newest ($new)"
    if [ "$WRITE" = 1 ]; then
        for f in "$ROOT"/.github/workflows/*.yml; do
            sed -i "s|$repo@$sha # $version\$|$repo@$new # $newest|" "$f"
        done
    fi
done
