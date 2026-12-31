#!/usr/bin/env bash
# Builds the directory the `cef-dll-sys` build script wants in CEF_PATH when the public CEF download has no
# build of the CEF line the crate is on (the fork's lines before the public archive catches up).
#
#   prepare-cef-sdk.sh <linux|windows|macos> <dest-dir> [runtime-dir | --download-runtime]
#
# The directory is the layout a stock "minimal" CEF archive has after cef-dll-sys flattens it:
#   - the SDK kit published in agentmuxai/cef (CMakeLists.txt, cmake/, include/, libcef_dll/, and any small
#     Release/ files such as the Windows import libraries), with Release/ and Resources/ flattened into <dest-dir>;
#   - the runtime files from <runtime-dir> (the pinned runtime a build already downloads), when one is given, or the
#     pinned runtime itself, downloaded, with --download-runtime (Linux and Windows; macOS's framework is not needed to
#     build the wrapper);
#   - an archive.json that names the kit's CEF line, which cef-dll-sys checks against its own version.
# A Windows directory without bootstrap.exe and bootstrapc.exe is an error: they are the sandbox's launchers,
# and a build without them runs the renderer unsandboxed.
# It prints the directory on the last line, so a workflow can `echo "CEF_PATH=$(...)" >> "$GITHUB_ENV"`.
#
# A finished directory is left untouched while the pins, this script and the arguments stay the same
# (<dest-dir>.stamp records them): cef-dll-sys watches the directory, so rewriting it would make every cargo run
# download it again and rebuild. A <runtime-dir> argument is always copied afresh.
#
# The kit's release tag (CEF_SDK_TAG) and, per platform, its asset name and sha256 (CEF_SDK_<PLATFORM>_ASSET and
# _SHA256) come from cef-runtime-pins.sh.
# CEF_SDK_FILE overrides the download with a local kit archive (a test, or a kit not published yet).
set -euo pipefail

# The hash of a file, from stdin so a file name never changes the output (macOS has shasum, not sha256sum).
sha256_of() {
  local have_sum=0
  command -v sha256sum >/dev/null 2>&1 && have_sum=1
  if [ "$have_sum" = 1 ]; then
    sha256sum < "$1" | cut -d' ' -f1
  else
    shasum -a 256 < "$1" | cut -d' ' -f1
  fi
}

platform="${1:-}"
dest="${2:-}"
runtime="${3:-}"
if [ -z "$platform" ] || [ -z "$dest" ]; then
  echo "usage: prepare-cef-sdk.sh <linux|windows|macos> <dest-dir> [runtime-dir | --download-runtime]" >&2
  exit 2
fi
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
pins="${CEF_PINS_FILE:-$here/cef-runtime-pins.sh}"
# shellcheck source=/dev/null
source "$pins"

case "$platform" in
  linux) asset="${CEF_SDK_LINUX_ASSET:-}"; want="${CEF_SDK_LINUX_SHA256:-}" ;;
  windows) asset="${CEF_SDK_WINDOWS_ASSET:-}"; want="${CEF_SDK_WINDOWS_SHA256:-}" ;;
  macos) asset="${CEF_SDK_MACOS_ASSET:-}"; want="${CEF_SDK_MACOS_SHA256:-}" ;;
  *) echo "unknown platform: $platform" >&2; exit 2 ;;
esac

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# On Windows, print a path the caller (cargo, not bash) can open.
print_dest() {
  local out
  out="$(cd "$dest" && pwd)"
  if command -v cygpath >/dev/null 2>&1; then out="$(cygpath -m "$out")"; fi
  echo "$out"
}

# Whether <dest-dir> has what a finished run puts there.
assembled() {
  local f needed=(CMakeLists.txt include/cef_version.h archive.json)
  if [ "$platform" = "windows" ]; then needed+=(bootstrap.exe bootstrapc.exe); fi
  if [ "$runtime" = "--download-runtime" ] && [ "$platform" = "windows" ]; then needed+=(libcef.dll); fi
  if [ "$runtime" = "--download-runtime" ] && [ "$platform" = "linux" ]; then needed+=(libcef.so); fi
  for f in "${needed[@]}"; do [ -f "$dest/$f" ] || return 1; done
  [ -d "$dest/cmake" ] && [ -d "$dest/libcef_dll" ]
}

winpin="${CEF_WINDOWS_PIN_FILE:-$here/windows-runtime-pin.sh}"
stamp="${dest%/}.stamp"
for f in "$pins" "$winpin" "${BASH_SOURCE[0]}" "${CEF_SDK_FILE:-}"; do
  if [ -f "$f" ]; then cat "$f"; fi
done > "$work/inputs"
key="$platform $runtime $(sha256_of "$work/inputs")"
if { [ -z "$runtime" ] || [ "$runtime" = "--download-runtime" ]; } && [ "$(cat "$stamp" 2>/dev/null)" = "$key" ] && assembled; then
  print_dest
  exit 0
fi

archive="${CEF_SDK_FILE:-}"
if [ -z "$archive" ]; then
  tag="${CEF_SDK_TAG:-}"
  if [ -z "$tag" ] || [ -z "$asset" ] || [ -z "$want" ]; then
    echo "ERROR: $pins carries no SDK kit pin for $platform" >&2
    exit 1
  fi
  archive="$work/kit.tar.gz"
  # The release is public: no token is needed.
  curl --proto '=https' --tlsv1.2 --retry 5 --retry-connrefused --location --silent --show-error --fail \
    --output "$archive" \
    "https://github.com/agentmuxai/cef/releases/download/$tag/$asset"
fi
if [ -n "$want" ] && [ -z "${CEF_SDK_FILE:-}" ]; then
  got="$(sha256_of "$archive")"
  if [ "$got" != "$want" ]; then
    echo "ERROR: the SDK kit ${asset:-$archive} has sha256 $got, the pin says $want" >&2
    exit 1
  fi
fi

mkdir -p "$work/kit"
# GNU tar warns about the extended keywords a tar made on macOS leaves; bsdtar (macOS) has no such option and no warning.
tar_quiet=""
if grep -q "GNU tar" <<< "$(tar --version 2>/dev/null)"; then tar_quiet="--warning=no-unknown-keyword"; fi
# shellcheck disable=SC2086
tar $tar_quiet -xzf "$archive" -C "$work/kit"
# One top folder, named by the kit.
top="$(find "$work/kit" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
if [ -z "$top" ] || [ ! -f "$top/CMakeLists.txt" ] || [ ! -f "$top/include/cef_api_versions.h" ]; then
  echo "ERROR: the SDK kit has no CMakeLists.txt and include/cef_api_versions.h" >&2
  exit 1
fi

rm -f "$stamp"
rm -rf "$dest"
mkdir -p "$dest"
# Release/ (and, off macOS, Resources/) flatten into the directory, as cef-dll-sys does with a stock archive.
if [ -d "$top/Release" ]; then cp -R "$top/Release/." "$dest/"; fi
if [ "$platform" != "macos" ] && [ -d "$top/Resources" ]; then cp -R "$top/Resources/." "$dest/"; fi
cp "$top/CMakeLists.txt" "$dest/"
for d in cmake include libcef_dll; do cp -R "$top/$d" "$dest/$d"; done

if [ "$runtime" = "--download-runtime" ] && [ "$platform" != "macos" ]; then
  # The pinned runtime, from the public release. Linux's archive is checked against its pinned sha256; Windows's
  # libcef.dll is checked against the Windows pin.
  if [ "$platform" = "linux" ]; then
    rt_tag="${CEF_LINUX_RUNTIME_TAG:-}"; rt_asset="$rt_tag.tar.gz"; rt_want="${CEF_LINUX_RUNTIME_SHA256:-}"
  else
    # shellcheck source=/dev/null
    source "$winpin"
    rt_tag="${CEF_WINDOWS_RELEASE_TAG:-}"; rt_asset="${CEF_WINDOWS_ASSET:-}"; rt_want=""
  fi
  if [ -z "$rt_tag" ] || [ "$rt_asset" = ".tar.gz" ] || [ -z "$rt_asset" ]; then
    echo "ERROR: no pinned $platform runtime to download" >&2
    exit 1
  fi
  rt_archive="$work/runtime-archive"
  curl --proto '=https' --tlsv1.2 --retry 5 --retry-connrefused --location --silent --show-error --fail \
    --output "$rt_archive" \
    "https://github.com/agentmuxai/cef/releases/download/$rt_tag/$rt_asset"
  if [ -n "$rt_want" ]; then
    got="$(sha256_of "$rt_archive")"
    if [ "$got" != "$rt_want" ]; then
      echo "ERROR: $rt_tag's archive has sha256 $got, the pin says $rt_want" >&2
      exit 1
    fi
  fi
  mkdir -p "$work/runtime"
  case "$rt_asset" in
    *.zip)
      # git-bash's tar is GNU tar and can't read a zip; try what a runner or a developer machine has.
      unzip -q "$rt_archive" -d "$work/runtime" 2>/dev/null \
        || python3 -m zipfile -e "$rt_archive" "$work/runtime" 2>/dev/null \
        || python -m zipfile -e "$rt_archive" "$work/runtime" 2>/dev/null \
        || bsdtar -xf "$rt_archive" -C "$work/runtime" 2>/dev/null \
        || "${SYSTEMROOT:-/c/Windows}/System32/tar.exe" -xf "$(cygpath -w "$rt_archive" 2>/dev/null || echo "$rt_archive")" -C "$(cygpath -w "$work/runtime" 2>/dev/null || echo "$work/runtime")" 2>/dev/null \
        || powershell.exe -NoProfile -Command "Expand-Archive -LiteralPath '$(cygpath -w "$rt_archive" 2>/dev/null)' -DestinationPath '$(cygpath -w "$work/runtime" 2>/dev/null)' -Force" 2>/dev/null \
        || { echo "ERROR: nothing here can unpack a zip (unzip, python, bsdtar, Windows tar, PowerShell)" >&2; exit 1; } ;;
    *) tar -xzf "$rt_archive" -C "$work/runtime" ;;
  esac
  # The directory that holds the library, whether or not the archive has a top folder.
  lib="$(find "$work/runtime" \( -name libcef.so -o -name libcef.dll \) | head -n 1)"
  if [ -z "$lib" ]; then echo "ERROR: no libcef in the $rt_tag archive" >&2; exit 1; fi
  if [ "$platform" = "windows" ]; then
    got="$(sha256_of "$lib")"
    if [ "$got" != "${CEF_WINDOWS_LIBCEF_SHA256:-}" ]; then
      echo "ERROR: libcef.dll in $rt_tag has sha256 $got, the pin says ${CEF_WINDOWS_LIBCEF_SHA256:-none}" >&2
      exit 1
    fi
  fi
  cp -R "$(dirname "$lib")/." "$dest/"
elif [ -n "$runtime" ] && [ "$runtime" != "--download-runtime" ]; then
  if [ ! -d "$runtime" ]; then echo "ERROR: runtime dir $runtime does not exist" >&2; exit 1; fi
  cp -R "$runtime/." "$dest/"
fi

if [ "$platform" = "windows" ]; then
  for launcher in bootstrap.exe bootstrapc.exe; do
    if [ ! -f "$dest/$launcher" ]; then
      echo "ERROR: no $launcher from the SDK kit or the runtime: a Windows build without it has no renderer sandbox" >&2
      exit 1
    fi
  done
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

printf '%s\n' "$key" > "$stamp"
print_dest
