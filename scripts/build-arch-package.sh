#!/usr/bin/env bash
# Build AgentMux's Arch Linux package (agentmux-<v>-1-x86_64.pkg.tar.zst) from the release's portable tarball.
#
# Usage (in an archlinux container, as root; the workflow mounts the repository and the tarball):
#   bash scripts/build-arch-package.sh <AgentMux_<v>_amd64-portable.tar.xz> <output directory>
#
# What it does: fills packaging/arch/PKGBUILD (the version, the dependencies from scripts/linux-package-deps-arch.list, and the
# SHA-256 of each source: the tarball's is of the very file it builds from), runs makepkg as an unprivileged user (makepkg
# refuses root), then proves the package: its metadata, namcap, an install with its dependencies resolved from the repositories,
# `ldd` on every binary it carries (a missing library or a wrong dependency name fails here, not on a user's machine), and
# `agentmux --version`. The package is not signed here: the repository job signs it
# (docs/specs/SPEC_PACMAN_REPOSITORY_FOR_ARCH_AND_OMARCHY_2026_12_08.md §3, §4).
set -euo pipefail

TARBALL="${1:?usage: build-arch-package.sh <portable tarball> <output directory>}"
OUT="${2:?usage: build-arch-package.sh <portable tarball> <output directory>}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/.." && pwd)"

[ "$(id -u)" = 0 ] || { echo "build-arch-package: run as root in an archlinux container (it installs packages and drops to a build user)" >&2; exit 2; }
[ -f "$TARBALL" ] || { echo "build-arch-package: $TARBALL not found" >&2; exit 2; }
NAME="$(basename "$TARBALL")"
if ! [[ "$NAME" =~ ^AgentMux_([0-9]+\.[0-9]+\.[0-9]+)_amd64-portable\.tar\.xz$ ]]; then
    echo "build-arch-package: $NAME is not a release's portable tarball (AgentMux_<x.y.z>_amd64-portable.tar.xz)" >&2
    exit 2
fi
VERSION="${BASH_REMATCH[1]}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

echo "::group::Install the build tools"
pacman -Syu --noconfirm --needed base-devel namcap
echo "::endgroup::"

# The dependencies are named from the list, checked against the runtime the tarball carries.
WORK="$(mktemp -d /tmp/agentmux-arch.XXXXXX)"
mkdir -p "$WORK/extract"
tar -xf "$TARBALL" -C "$WORK/extract" AgentMux/usr
bash "$HERE/linux-package-deps.sh" arch-covered
bash "$HERE/linux-package-deps.sh" check "$WORK/extract/AgentMux/usr"
DEPENDS="$(bash "$HERE/linux-package-deps.sh" arch "$WORK/extract/AgentMux/usr" | sed "s/.*/'&'/" | tr '\n' ' ' | sed 's/ $//')"
rm -rf "$WORK/extract"

# The build directory: the PKGBUILD, and the files it names next to it (the tarball is the one it was told to build from).
B="$WORK/build"
mkdir -p "$B"
cp "$TARBALL" "$B/$NAME"
cp "$REPO/scripts/agentmux-install-update.sh" "$REPO/scripts/install-userns-apparmor-fix.sh" "$B/"
SUMS=""
for f in "$NAME" agentmux-install-update.sh install-userns-apparmor-fix.sh; do
    SUMS="$SUMS'$(sha256sum < "$B/$f" | cut -d' ' -f1)' "
done
sed -e "s|@VERSION@|$VERSION|" -e "s|@DEPENDS@|$DEPENDS|" -e "s|@SHA256SUMS@|${SUMS% }|" "$REPO/packaging/arch/PKGBUILD" > "$B/PKGBUILD"
if grep -q '@[A-Z0-9_]*@' "$B/PKGBUILD"; then
    echo "build-arch-package: a marker is left in the PKGBUILD:" >&2
    grep -n '@[A-Z0-9_]*@' "$B/PKGBUILD" >&2
    exit 1
fi

# A smaller compression level than makepkg's default: the payload is a whole browser runtime, and the default (-20) costs minutes.
cp /etc/makepkg.conf "$WORK/makepkg.conf"
echo "COMPRESSZST=(zstd -c -T0 -15 -)" >> "$WORK/makepkg.conf"
chmod 644 "$WORK/makepkg.conf"

useradd -m builder 2>/dev/null || true
chown -R builder:builder "$B"
chmod 755 "$WORK"
echo "::group::makepkg"
( cd "$B" && runuser -u builder -- makepkg --config "$WORK/makepkg.conf" --nodeps --noconfirm --force --noprogressbar )
echo "::endgroup::"

PKG="$B/agentmux-${VERSION}-1-x86_64.pkg.tar.zst"
if [ ! -f "$PKG" ]; then
    echo "build-arch-package: makepkg did not make $PKG:" >&2
    ls -l "$B" >&2
    exit 1
fi

echo "::group::The package"
pacman -Qip "$PKG"
pacman -Qlp "$PKG" | awk '{print $2}' > "$WORK/files.txt"
echo "$(wc -l < "$WORK/files.txt") paths"
echo "::endgroup::"
for f in /usr/bin/agentmux /opt/agentmux/bin/agentmux-launcher /opt/agentmux/bin/agentmux-cef /opt/agentmux/bin/agentmux-install-update \
         /usr/share/applications/agentmux.desktop /usr/share/polkit-1/actions/ai.agentmux.install-update.policy \
         /usr/share/polkit-1/actions/ai.agentmux.vault-confirm.policy /etc/pam.d/agentmux; do
    grep -qx "$f" "$WORK/files.txt" || { echo "build-arch-package: the package lacks $f" >&2; exit 1; }
done
meta="$(pacman -Qip "$PKG")"
grep -qE "^Name +: agentmux$" <<< "$meta" || { echo "build-arch-package: the package is not named agentmux" >&2; exit 1; }
grep -qE "^Version +: ${VERSION}-1$" <<< "$meta" || { echo "build-arch-package: the package version is not ${VERSION}-1" >&2; exit 1; }

echo "::group::namcap"
namcap "$PKG" | tee "$WORK/namcap.txt" || true
echo "::endgroup::"
# The one error namcap gives that is meant: the runtime lives under /opt/agentmux, as in the .deb and the .rpm (one layout on every
# distribution, which the install helper and the updater rely on), and namcap wants ELF files under /usr.
if grep -E '^agentmux E:' "$WORK/namcap.txt" | grep -vF "ELF files outside of a valid path ('opt/')"; then
    echo "build-arch-package: namcap reports errors (above)" >&2
    exit 1
fi

echo "::group::Install it, its dependencies from the repositories"
pacman -U --noconfirm "$PKG"
echo "::endgroup::"

# Every ELF file of the package finds every library it needs.
bad=0
while IFS= read -r -d '' f; do
    [ "$(head -c4 "$f" 2>/dev/null | tr -d '\0')" = $'\x7f'ELF ] || continue
    if grep -q 'not found' <<< "$(LD_LIBRARY_PATH=/opt/agentmux/bin ldd "$f" 2>/dev/null)"; then
        echo "build-arch-package: $f needs a library the system does not have:" >&2
        LD_LIBRARY_PATH=/opt/agentmux/bin ldd "$f" 2>&1 | grep 'not found' >&2
        bad=1
    fi
done < <(find /opt/agentmux -type f -print0)
[ "$bad" = 0 ] || exit 1
echo "every binary of the package finds its libraries"

got="$(runuser -u builder -- /usr/bin/agentmux --version 2>&1 || true)"
echo "agentmux --version: $got"
grep -qF "$VERSION" <<< "$got" || { echo "build-arch-package: agentmux --version does not say $VERSION" >&2; exit 1; }

cp "$PKG" "$OUT/"
echo "built $OUT/$(basename "$PKG")"
