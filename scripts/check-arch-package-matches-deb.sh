#!/usr/bin/env bash
# The Arch package puts the same files at the same paths as the .deb (docs/specs/SPEC_PACMAN_REPOSITORY_FOR_ARCH_AND_OMARCHY_2026_12_08.md §3),
# so the launcher, the install helper and the updater see one layout on every distribution. This compares the two of one release.
#
# Usage:  check-arch-package-matches-deb.sh <agentmux-<v>-1-x86_64.pkg.tar.zst> <AgentMux_<v>_amd64.deb>
# Needs:  dpkg-deb, zstd, tar (an Ubuntu runner has them; `sudo apt-get install zstd` where not).
#
# Compared: the set of files and links (directories and the package metadata files do not count), the content of the /usr/bin/agentmux
# wrapper, and the mode of every file. Not compared: owners, times, and the package's own metadata.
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

# "<mode> <path>" for every file, "link <path> -> <target>" for every link.
listing() {
    (cd "$1" && find . \( -type f -o -type l \) -print0 | sort -z | while IFS= read -r -d '' p; do
        if [ -L "$p" ]; then echo "link ${p#.} -> $(readlink "$p")"; else echo "$(stat -c '%a' "$p") ${p#.}"; fi
    done)
}
listing "$T/arch" > "$T/arch.txt"
listing "$T/deb" > "$T/deb.txt"

rc=0
if ! diff -u "$T/deb.txt" "$T/arch.txt" > "$T/diff.txt"; then
    echo "check-arch-package-matches-deb: the Arch package and the .deb differ ('-' the .deb only, '+' the Arch package only):" >&2
    cat "$T/diff.txt" >&2
    rc=1
fi
if ! cmp -s "$T/deb/usr/bin/agentmux" "$T/arch/usr/bin/agentmux"; then
    echo "check-arch-package-matches-deb: the /usr/bin/agentmux wrapper differs:" >&2
    diff -u "$T/deb/usr/bin/agentmux" "$T/arch/usr/bin/agentmux" >&2 || true
    rc=1
fi
# The desktop entries are made from the same templates; only the window class may differ (the .deb takes the channel from its own build).
for f in usr/share/applications/agentmux.desktop usr/share/applications/agentmux-links.desktop; do
    if ! diff -q <(sed 's/^StartupWMClass=.*//' "$T/deb/$f") <(sed 's/^StartupWMClass=.*//' "$T/arch/$f") >/dev/null; then
        echo "check-arch-package-matches-deb: $f differs:" >&2
        diff -u "$T/deb/$f" "$T/arch/$f" >&2 || true
        rc=1
    fi
done
[ "$rc" = 0 ] && echo "check-arch-package-matches-deb: the same $(wc -l < "$T/deb.txt" | tr -d ' ') files at the same paths and modes"
exit "$rc"
