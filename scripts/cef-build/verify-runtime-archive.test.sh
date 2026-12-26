#!/usr/bin/env bash
# Tests for scripts/cef-build/verify-runtime-archive.sh.
#
# Usage: bash scripts/cef-build/verify-runtime-archive.test.sh    (exit 0 = all pass)
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$HERE/verify-runtime-archive.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
pass=0; fail=0
ok()  { pass=$((pass + 1)); printf '  PASS  %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf '  FAIL  %s\n     -> %s\n' "$1" "${2:-}"; }

printf 'a runtime\n' > "$TMP/a.tar.gz"
GOOD="$(sha256sum < "$TMP/a.tar.gz" | cut -d' ' -f1)"
printf 'CEF_LINUX_RUNTIME_TAG="lin-r2"\nCEF_LINUX_RUNTIME_SHA256="%s"\n' "$GOOD" > "$TMP/pins.sh"
printf 'CEF_LINUX_RUNTIME_TAG="lin-r2"\n' > "$TMP/pins-nohash.sh"

if bash "$SCRIPT" "$TMP/a.tar.gz" lin-r2 "$TMP/pins.sh" >/dev/null 2>&1; then ok "the pinned archive passes"; else bad "the pinned archive passes"; fi

printf 'another runtime\n' > "$TMP/b.tar.gz"
out="$(bash "$SCRIPT" "$TMP/b.tar.gz" lin-r2 "$TMP/pins.sh" 2>&1)"; code=$?
if [ "$code" -eq 1 ] && grep -q "the pin says $GOOD" <<< "$out"; then ok "another archive of the pinned tag fails and names both hashes"; else bad "another archive fails" "code=$code out=$out"; fi

if bash "$SCRIPT" "$TMP/b.tar.gz" lin-other "$TMP/pins.sh" >/dev/null 2>&1; then ok "a tag that is not pinned is not checked"; else bad "a tag that is not pinned is not checked"; fi

bash "$SCRIPT" "$TMP/a.tar.gz" lin-r2 "$TMP/pins-nohash.sh" >/dev/null 2>&1; code=$?
if [ "$code" -eq 1 ]; then ok "a pinned tag without a hash fails"; else bad "a pinned tag without a hash fails" "code=$code"; fi

bash "$SCRIPT" "$TMP/missing.tar.gz" lin-r2 "$TMP/pins.sh" >/dev/null 2>&1; code=$?
if [ "$code" -eq 2 ]; then ok "a missing archive is an error"; else bad "a missing archive is an error" "code=$code"; fi
bash "$SCRIPT" >/dev/null 2>&1; code=$?
if [ "$code" -eq 2 ]; then ok "no arguments is a usage error"; else bad "no arguments is a usage error" "code=$code"; fi

printf 'CEF_MACOS_RUNTIME_TAG="mac-r2"\nCEF_MACOS_RUNTIME_SHA256="%s"\n' "$GOOD" > "$TMP/pins-mac.sh"
printf 'CEF_MACOS_RUNTIME_TAG="mac-r2"\n' > "$TMP/pins-mac-nohash.sh"
if bash "$SCRIPT" "$TMP/a.tar.gz" mac-r2 "$TMP/pins-mac.sh" >/dev/null 2>&1; then ok "the pinned macOS archive passes"; else bad "the pinned macOS archive passes"; fi
bash "$SCRIPT" "$TMP/b.tar.gz" mac-r2 "$TMP/pins-mac.sh" >/dev/null 2>&1; code=$?
if [ "$code" -eq 1 ]; then ok "another archive of the pinned macOS tag fails"; else bad "another macOS archive fails" "code=$code"; fi
bash "$SCRIPT" "$TMP/a.tar.gz" mac-r2 "$TMP/pins-mac-nohash.sh" >/dev/null 2>&1; code=$?
if [ "$code" -eq 1 ]; then ok "a pinned macOS tag without a hash fails"; else bad "a pinned macOS tag without a hash fails" "code=$code"; fi

# The committed pins name a hash for each tag.
REAL="$HERE/cef-runtime-pins.sh"
for name in CEF_LINUX_RUNTIME_SHA256 CEF_MACOS_RUNTIME_SHA256; do
  if (source "$REAL"; value="${!name:-}"; [ "${#value}" -eq 64 ]); then ok "the committed $name has 64 digits"; else bad "the committed $name has 64 digits"; fi
done

# Every platform's build checks the runtime it downloads against a pinned hash, before using it.
WORKFLOWS="$HERE/../../.github/workflows"
line_of() { grep -n -m1 -- "$2" "$1" | cut -d: -f1; }
for platform in linux macos; do
  file="$WORKFLOWS/build-$platform.yml"
  get="$(line_of "$file" 'gh release download')"
  check="$(line_of "$file" 'bash scripts/cef-build/verify-runtime-archive.sh')"
  unpack="$(line_of "$file" 'tar -xzf /tmp/cef-extract')"
  if [ -n "$get" ] && [ -n "$check" ] && [ -n "$unpack" ] && [ "$get" -lt "$check" ] && [ "$check" -lt "$unpack" ]; then
    ok "build-$platform checks the download before unpacking it"
  else
    bad "build-$platform checks the download before unpacking it" "download=$get check=$check unpack=$unpack"
  fi
  if grep -q "key: cef-runtime-.*hashFiles('scripts/cef-build/cef-runtime-pins.sh')" "$file"; then
    ok "build-$platform's runtime cache is keyed by the pins"
  else
    bad "build-$platform's runtime cache is keyed by the pins"
  fi
done
# Windows checks libcef.dll as it is bundled: the workflow downloads the runtime and builds with package.sh, which
# runs `task bundle`, and bundling the Windows runtime runs the check.
if grep -q 'gh release download' "$WORKFLOWS/build-windows.yml" \
  && grep -q 'bash scripts/package.sh' "$WORKFLOWS/build-windows.yml" \
  && grep -q '^task bundle$' "$HERE/../package.sh" \
  && grep -q 'verify-cef-runtime-windows.sh "\$cefDir" || exit 1' "$HERE/../../Taskfile.yml" \
  && ! grep -q 'AGENTMUX_ALLOW_UNVERIFIED_CEF' "$WORKFLOWS/build-windows.yml"; then
  ok "build-windows's runtime is checked as it is bundled"
else
  bad "build-windows's runtime is checked as it is bundled"
fi

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
