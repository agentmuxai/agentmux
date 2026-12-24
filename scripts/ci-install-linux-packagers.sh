#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# Install the tools that pack the Linux release on a CI runner, at the versions in scripts/linux-packagers.pins:
# appimagetool and the AppImage runtime from their tagged GitHub releases, and fpm from RubyGems.
#
#   scripts/ci-install-linux-packagers.sh [<install dir>]
#
# Each download is refused unless its SHA-256 is the pinned one. `appimagetool` in the install dir is a wrapper
# that hands the pinned runtime to the real tool: without one, appimagetool downloads whatever runtime is newest
# while it builds. The install dir defaults to $HOME/.local/bin, where scripts/build-appimage-linux.sh looks.
#
# Test knobs: CI_PACKAGERS_PINS (another pins file), CI_PACKAGERS_PAUSE (seconds between download tries, 10).

set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PINS="${CI_PACKAGERS_PINS:-$HERE/linux-packagers.pins}"
PAUSE="${CI_PACKAGERS_PAUSE:-10}"
ATTEMPTS=3

die() { printf 'ci-install-linux-packagers: %s\n' "$*" >&2; exit 1; }

[ -f "$PINS" ] || die "pins file not found: $PINS"
pinned_version() { awk -v t="$1" '$1 == t { print $2; exit }' "$PINS"; }
pinned_hash() { awk -v f="$1" '$2 == f { print $1; exit }' "$PINS"; }

TOOL_VERSION="$(pinned_version appimagetool)"
RUNTIME_VERSION="$(pinned_version runtime)"
FPM_VERSION="$(pinned_version fpm)"
[ -n "$TOOL_VERSION" ] && [ -n "$RUNTIME_VERSION" ] && [ -n "$FPM_VERSION" ] \
    || die "$PINS must name a version for appimagetool, runtime and fpm"

DEST="${1:-$HOME/.local/bin}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$DEST" || die "cannot create $DEST"

# download <file name> <release url>: into $WORK, and only if it is the pinned file.
download() {
    local file="$1" url="$2/$1" want got="" n=1
    want="$(pinned_hash "$file")"
    [ -n "$want" ] || die "no pinned hash for $file in $PINS"
    while [ "$n" -le "$ATTEMPTS" ]; do
        rm -f "$WORK/$file"
        if curl --fail --silent --show-error --location --connect-timeout 20 --max-time 180 \
            --output "$WORK/$file" "$url"; then
            got="$(sha256sum < "$WORK/$file" | cut -d' ' -f1)"
            [ "$got" = "$want" ] && return 0
            # A wrong hash is not a network blip: a changed file stays wrong on every try.
            die "$file is not the pinned release: its SHA-256 is $got, the pin says $want"
        fi
        echo "ci-install-linux-packagers: download of $file failed (try $n of $ATTEMPTS)" >&2
        n=$((n + 1))
        [ "$n" -le "$ATTEMPTS" ] && sleep "$PAUSE"
    done
    die "could not download $url after $ATTEMPTS tries"
}

download appimagetool-x86_64.AppImage "https://github.com/AppImage/appimagetool/releases/download/$TOOL_VERSION"
download runtime-x86_64 "https://github.com/AppImage/type2-runtime/releases/download/$RUNTIME_VERSION"

cp "$WORK/appimagetool-x86_64.AppImage" "$WORK/runtime-x86_64" "$DEST/" || die "cannot copy into $DEST"
cat > "$DEST/appimagetool" <<'EOF' || die "cannot write $DEST/appimagetool"
#!/usr/bin/env bash
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec "$HERE/appimagetool-x86_64.AppImage" --runtime-file "$HERE/runtime-x86_64" "$@"
EOF
chmod +x "$DEST/appimagetool" "$DEST/appimagetool-x86_64.AppImage" || die "chmod failed"

# sudo: fpm goes into the runner's system Ruby, whose gem directory belongs to root; an install without it
# fails with Gem::FilePermissionError.
sudo gem install --no-document fpm --version "$FPM_VERSION" || die "gem couldn't install fpm $FPM_VERSION"
SAID="$(fpm --version 2>&1)" || die "fpm --version failed: $SAID"
[ "$SAID" = "$FPM_VERSION" ] || die "fpm says '$SAID', expected $FPM_VERSION"

# GitHub runners have no FUSE device, so appimagetool (itself an AppImage) unpacks itself to run.
if [ -n "${GITHUB_PATH:-}" ]; then echo "$DEST" >> "$GITHUB_PATH"; fi
if [ -n "${GITHUB_ENV:-}" ]; then echo "APPIMAGE_EXTRACT_AND_RUN=1" >> "$GITHUB_ENV"; fi
echo "ci-install-linux-packagers: appimagetool $TOOL_VERSION, runtime $RUNTIME_VERSION, fpm $FPM_VERSION in place"
