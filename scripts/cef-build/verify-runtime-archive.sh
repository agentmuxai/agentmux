#!/usr/bin/env bash
# The Linux or macOS CEF runtime archive a build downloaded is the one the pin names.
#
#   verify-runtime-archive.sh <archive> <tag> [pins-file]
#
# cef-runtime-pins.sh carries each archive's sha256 next to its tag (CEF_LINUX_RUNTIME_SHA256,
# CEF_MACOS_RUNTIME_SHA256). A build of a pinned tag must match it; a build of another tag (an explicit
# cef-runtime-tag input) has no pinned hash and is not checked. Exit 0 = fine, 1 = the archive is not the
# pinned one, 2 = bad arguments. The Windows runtime is checked by verify-cef-runtime-windows.sh.
set -euo pipefail

archive="${1:-}"
tag="${2:-}"
pins="${3:-scripts/cef-build/cef-runtime-pins.sh}"
if [ -z "$archive" ] || [ -z "$tag" ]; then
  echo "usage: verify-runtime-archive.sh <archive> <tag> [pins-file]" >&2
  exit 2
fi
if [ ! -f "$archive" ]; then
  echo "ERROR: $archive is not a file" >&2
  exit 2
fi

# shellcheck source=/dev/null
source "$pins"
if [ "$tag" = "${CEF_LINUX_RUNTIME_TAG:-}" ]; then
  hash_name=CEF_LINUX_RUNTIME_SHA256
elif [ "$tag" = "${CEF_MACOS_RUNTIME_TAG:-}" ]; then
  hash_name=CEF_MACOS_RUNTIME_SHA256
else
  echo "$tag is not a pinned Linux or macOS runtime: hash not checked"
  exit 0
fi
want="${!hash_name:-}"
if [ -z "$want" ]; then
  echo "ERROR: $pins pins $tag but carries no $hash_name" >&2
  exit 1
fi
# From stdin, never with the file as an argument: a file name that starts with a backslash changes the output.
# macOS may have shasum only.
if command -v sha256sum >/dev/null 2>&1; then
  got="$(sha256sum < "$archive" | cut -d' ' -f1)"
else
  got="$(shasum -a 256 < "$archive" | cut -d' ' -f1)"
fi
if [ "$got" != "$want" ]; then
  echo "ERROR: $tag's archive has sha256 $got, the pin says $want" >&2
  exit 1
fi
echo "$tag: archive sha256 matches the pin"
