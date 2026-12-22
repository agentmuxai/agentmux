#!/usr/bin/env bash
# The Arch package puts the same files at the same paths as the .deb (docs/specs/SPEC_PACMAN_REPOSITORY_FOR_ARCH_AND_OMARCHY_2026_12_08.md §3),
# so the launcher, the install helper and the updater see one layout on every distribution. This compares the two of one release.
#
# Usage:  check-arch-package-matches-deb.sh <agentmux-<v>-1-x86_64.pkg.tar.zst> <AgentMux_<v>_amd64.deb>
# Needs:  dpkg-deb, zstd, tar (an Ubuntu runner has them; `sudo apt-get install zstd` where not).
#
# Compared: the set of files and links (directories and the package metadata files do not count), the mode and the SHA-256 of every file
# (the package is built from the same tarball, so a bad container or mirror cannot change a binary unseen), and the target of every link.
# Not compared: owners, times, and the package's own metadata. A file that differs on purpose goes on ALLOWED_TO_DIFFER below, by path.
# Exit: 0 they match; 1 they differ (the difference is printed); 2 bad arguments or a missing tool.
set -euo pipefail

PKG="${1:-}"
DEB="${2:-}"
[ -f "$PKG" ] && [ -f "$DEB" ] || { echo "usage: check-arch-package-matches-deb.sh <package.pkg.tar.zst> <package.deb>" >&2; exit 2; }
for t in dpkg-deb zstd tar; do command -v "$t" >/dev/null || { echo "check-arch-package-matches-deb: $t not found" >&2; exit 2; }; done

T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
mkdir "$T/arch" "$T/deb"
tar --zstd -xf "$PKG" -C "$T/arch"
dpkg-deb -x "$DEB" "$T/deb"
rm -f "$T"/arch/.PKGINFO "$T"/arch/.MTREE "$T"/arch/.BUILDINFO "$T"/arch/.INSTALL "$T"/arch/.CHANGELOG

# "<mode> <sha256> <path>" for every file, "link <path> -> <target>" for every link.
listing() {
    (cd "$1" && find . \( -type f -o -type l \) -print0 | sort -z | while IFS= read -r -d '' p; do
        if [ -L "$p" ]; then echo "link ${p#.} -> $(readlink "$p")"; else echo "$(stat -c '%a' "$p") $(sha256sum < "$p" | cut -d' ' -f1) ${p#.}"; fi
    done)
}
# Paths that differ between the two on purpose, one per line, each with its reason beside it.
ALLOWED_TO_DIFFER=(
    # fpm writes a changelog for dpkg into the .deb (the first run, on v0.60.62, found it the only difference); an Arch package carries none.
    /usr/share/doc/agentmux/changelog.gz
)

drop_allowed() {
    local p
    if [ "${#ALLOWED_TO_DIFFER[@]}" = 0 ]; then cat; return; fi
    local args=()
    for p in "${ALLOWED_TO_DIFFER[@]}"; do args+=(-e " $p\$" -e " ${p} -> "); done
    grep -v "${args[@]}" || true
}
listing "$T/arch" | drop_allowed > "$T/arch.txt"
listing "$T/deb" | drop_allowed > "$T/deb.txt"

if ! diff -u "$T/deb.txt" "$T/arch.txt" > "$T/diff.txt"; then
    echo "check-arch-package-matches-deb: the Arch package and the .deb differ ('-' the .deb only, '+' the Arch package only; mode, SHA-256, path):" >&2
    cat "$T/diff.txt" >&2
    exit 1
fi
echo "check-arch-package-matches-deb: the same $(wc -l < "$T/deb.txt" | tr -d ' ') files and links, byte for byte, at the same paths and modes"
