#!/usr/bin/env bash
# Builds the directory the `cef-dll-sys` build script wants in CEF_PATH when the public CEF download has no
# build of the CEF line the crate is on (the fork's lines before the public archive catches up).
#
#   prepare-cef-sdk.sh <linux|windows|macos> <dest-dir> [runtime-dir]
#
# The directory is the layout a stock "minimal" CEF archive has after cef-dll-sys flattens it:
#   - the SDK kit published in agentmuxai/cef (CMakeLists.txt, cmake/, include/, libcef_dll/, and any small
#     Release/ files such as the Windows import libraries), with Release/ and Resources/ flattened into <dest-dir>;
#   - the runtime files from <runtime-dir> (the pinned runtime a build already downloads), when one is given;
#   - an archive.json that names the kit's CEF line, which cef-dll-sys checks against its own version.
# It prints the directory on the last line, so a workflow can `echo "CEF_PATH=$(...)" >> "$GITHUB_ENV"`.
#
# The kit's tag and sha256 per platform come from cef-runtime-pins.sh (CEF_SDK_<PLATFORM>_TAG and _SHA256).
# CEF_SDK_FILE overrides the download with a local kit archive (a test, or a kit not published yet).
set -euo pipefail

platform="${1:-}"
dest="${2:-}"
runtime="${3:-}"
if [ -z "$platform" ] || [ -z "$dest" ]; then
  echo "usage: prepare-cef-sdk.sh <linux|windows|macos> <dest-dir> [runtime-dir]" >&2
  exit 2
fi
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
pins="${CEF_PINS_FILE:-$here/cef-runtime-pins.sh}"
# shellcheck source=/dev/null
source "$pins"

case "$platform" in
  linux) tag="${CEF_SDK_LINUX_TAG:-}"; want="${CEF_SDK_LINUX_SHA256:-}" ;;
  windows) tag="${CEF_SDK_WINDOWS_TAG:-}"; want="${CEF_SDK_WINDOWS_SHA256:-}" ;;
  macos) tag="${CEF_SDK_MACOS_TAG:-}"; want="${CEF_SDK_MACOS_SHA256:-}" ;;
  *) echo "unknown platform: $platform" >&2; exit 2 ;;
esac

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
archive="${CEF_SDK_FILE:-}"
if [ -z "$archive" ]; then
  if [ -z "$tag" ] || [ -z "$want" ]; then
    echo "ERROR: $pins carries no SDK kit pin for $platform" >&2
    exit 1
  fi
  archive="$work/kit.tar.gz"
  # The release is public: no token is needed.
  curl --proto '=https' --tlsv1.2 --retry 5 --retry-connrefused --location --silent --show-error --fail \
    --output "$archive" \
    "https://github.com/agentmuxai/cef/releases/download/$tag/$tag.tar.gz"
fi
if [ -n "$want" ] && [ -z "${CEF_SDK_FILE:-}" ]; then
  got="$(sha256sum < "$archive" | cut -d' ' -f1)"
  if [ "$got" != "$want" ]; then
    echo "ERROR: the SDK kit $tag has sha256 $got, the pin says $want" >&2
    exit 1
  fi
fi

mkdir -p "$work/kit"
tar -xzf "$archive" -C "$work/kit"
# One top folder, named by the kit.
top="$(find "$work/kit" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
if [ -z "$top" ] || [ ! -f "$top/CMakeLists.txt" ] || [ ! -f "$top/include/cef_api_versions.h" ]; then
  echo "ERROR: the SDK kit has no CMakeLists.txt and include/cef_api_versions.h" >&2
  exit 1
fi

rm -rf "$dest"
mkdir -p "$dest"
# Release/ (and, off macOS, Resources/) flatten into the directory, as cef-dll-sys does with a stock archive.
if [ -d "$top/Release" ]; then cp -R "$top/Release/." "$dest/"; fi
if [ "$platform" != "macos" ] && [ -d "$top/Resources" ]; then cp -R "$top/Resources/." "$dest/"; fi
cp "$top/CMakeLists.txt" "$dest/"
for d in cmake include libcef_dll; do cp -R "$top/$d" "$dest/$d"; done

if [ -n "$runtime" ]; then
  if [ ! -d "$runtime" ]; then echo "ERROR: runtime dir $runtime does not exist" >&2; exit 1; fi
  cp -R "$runtime/." "$dest/"
fi

# archive.json: the name's version part is the CEF line with a pre-release tag, so it never exceeds the version
# cef-dll-sys expects (its check is "archive <= expected").
line="$(sed -n 's/^#define CEF_VERSION_MAJOR \([0-9]*\)$/\1/p' "$dest/include/cef_version.h" | head -n 1)"
chromium="$(sed -n 's/^#define CEF_VERSION "[^+]*+[^+]*+chromium-\([0-9.]*\)"$/\1/p' "$dest/include/cef_version.h" | head -n 1)"
if [ -z "$line" ] || [ -z "$chromium" ]; then
  echo "ERROR: could not read the CEF line from include/cef_version.h" >&2
  exit 1
fi
build_number="$(printf '%s' "$chromium" | cut -d. -f1-3)"
printf '{\n  "type": "minimal",\n  "name": "cef_binary_%s-agentmux",\n  "sha1": ""\n}\n' "$build_number" > "$dest/archive.json"

echo "$(cd "$dest" && pwd)"
