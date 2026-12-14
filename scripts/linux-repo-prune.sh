#!/usr/bin/env bash
# Decide which versions of the AgentMux packages the apt, dnf and pacman repository keeps.
#
#   scripts/linux-repo-prune.sh --count 5 [--add 0.60.50] < keys.txt
#
# Reads the object keys of the repository's packages, one per line, from stdin: `.deb` files under apt/pool
# (`AgentMux_<version>_amd64.deb`), `.rpm` files under rpm/x86_64 (`AgentMux-<version>-1.x86_64.rpm`) and Arch
# packages under arch/x86_64 (`agentmux-<version>-1-x86_64.pkg.tar.zst`, each with its `.sig`, which stays or goes with it).
# Prints one line per key:
#
#   keep <key>      one of the newest --count versions of its kind
#   delete <key>    an older version
#   other <key>     not a package this script names (never deleted)
#
# --add VERSION counts a version being published now among the newest, whether or not its files are in the
# list yet, so a release keeps room for itself: --count 5 leaves four older versions and the new one. It is
# always kept, even when it is older than the newest --count (a republish of an old release), and that run
# then keeps one more than --count.
# Versions sort as version numbers (`sort -V`), so 0.60.10 is newer than 0.60.9.
#
# It only reads and prints. What to do with the lines (download the kept files, remove the deleted ones) is the
# caller's (publish-linux-repo.yml), which removes nothing unless it is told to.
set -euo pipefail

count=""
add=""
while [ $# -gt 0 ]; do
    case "$1" in
        --count) count="${2:-}"; shift 2 ;;
        --add) add="${2:-}"; shift 2 ;;
        *) echo "usage: $0 --count N [--add VERSION] < keys" >&2; exit 2 ;;
    esac
done
[[ "$count" =~ ^[1-9][0-9]*$ ]] || { echo "--count needs a whole number of 1 or more" >&2; exit 2; }
if [ -n "$add" ] && ! [[ "$add" =~ ^[0-9][0-9A-Za-z.+~-]*$ ]]; then echo "--add needs a version like 0.60.8" >&2; exit 2; fi

keys="$(mktemp)"
trap 'rm -f "$keys"' EXIT
cat > "$keys"

# The version a key names, by kind; empty for a key that is not a package of that kind.
version_of() { # kind key
    case "$1" in
        deb) [[ "$2" =~ (^|/)AgentMux_([0-9][0-9A-Za-z.+~-]*)_amd64\.deb$ ]] && echo "${BASH_REMATCH[2]}" || true ;;
        rpm) [[ "$2" =~ (^|/)AgentMux-([0-9][0-9A-Za-z.+~-]*)-1\.x86_64\.rpm$ ]] && echo "${BASH_REMATCH[2]}" || true ;;
        arch) [[ "$2" =~ (^|/)agentmux-([0-9][0-9A-Za-z.+~-]*)-1-x86_64\.pkg\.tar\.zst(\.sig)?$ ]] && echo "${BASH_REMATCH[2]}" || true ;;
    esac
}

for kind in deb rpm arch; do
    versions="$(
        while IFS= read -r key; do version_of "$kind" "$key"; done < "$keys"
        [ -z "$add" ] || echo "$add"
    )"
    # The newest --count distinct versions of this kind, and always the version being published: a republish of an
    # older release (a manual run with an old version) must not remove the files it has just put back.
    keep="$(
        printf '%s\n' "$versions" | sed '/^$/d' | sort -V -u | tail -n "$count"
        [ -z "$add" ] || echo "$add"
    )"
    while IFS= read -r key; do
        v="$(version_of "$kind" "$key")"
        [ -n "$v" ] || continue
        if printf '%s\n' "$keep" | grep -Fxq -- "$v"; then echo "keep $key"; else echo "delete $key"; fi
    done < "$keys"
done

# Whatever is no kind of package (the Arch database files among it).
while IFS= read -r key; do
    [ -z "$(version_of deb "$key")" ] && [ -z "$(version_of rpm "$key")" ] && [ -z "$(version_of arch "$key")" ] && [ -n "$key" ] && echo "other $key" || true
done < "$keys"
