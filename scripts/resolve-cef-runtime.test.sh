#!/usr/bin/env bash
# resolve-cef-runtime.test.sh — behaviour tests for resolve-cef-runtime.sh.
#
# The bug (#50232): a machine with an old local ~/cef-build tree had it used
# blindly, bundling a stale runtime the host then rejected at launch. These
# cases drive the real script with fake trees and a pin we control:
#   - a local tree matching the pin is used, and says so;
#   - a mismatched local tree is NOT used: the pinned cache is preferred, and
#     with no pin available it is a clear refusal, not a silent stale bundle;
#   - no local tree falls through to the pin, then the cargo cache;
#   - the explicit override keeps its strict behaviour.
#
# No CEF, no network: AGENTMUX_CEF_SKIP_FETCH=1, a temp cache, a temp pin file.
#
# Usage: bash scripts/resolve-cef-runtime.test.sh   (exit 0 = all pass)
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$HERE/resolve-cef-runtime.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
pass=0; fail=0
ok()  { pass=$((pass + 1)); printf '  PASS  %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf '  FAIL  %s\n     -> %s\n' "$1" "${2:-}"; }

printf 'CEF_LINUX_RUNTIME_TAG="cef-linux-x86_64-156.0.8078.129-codecs-r1"\nCEF_LINUX_RUNTIME_SHA256="deadbeef"\n' > "$TMP/pins.sh"

HOME_DIR="$TMP/home"
CACHE_DIR="$TMP/cache"
mkdir -p "$HOME_DIR" "$CACHE_DIR"

# runtime <name> <version> [libcef-content]
runtime() {
    local d="$TMP/$1"
    mkdir -p "$d"
    printf 'libcef %s\n' "$2" > "$d/libcef.so"
    printf 'icu\n' > "$d/icudtl.dat"
    printf '%s\n' "$d"
}
local_runtime() {
    local d="$HOME_DIR/cef-build/chromium_git/chromium/src/out/Release_GN_x64"
    mkdir -p "$d"
    printf 'libcef %s\n' "$1" > "$d/libcef.so"
    printf 'icu\n' > "$d/icudtl.dat"
}
pin_cache() {
    local d="$CACHE_DIR/cef-linux-x86_64-156.0.8078.129-codecs-r1"
    mkdir -p "$d"
    printf 'libcef %s\n' "$1" > "$d/libcef.so"
    printf 'icu\n' > "$d/icudtl.dat"
}
run() {  # run [VAR=value ...] -- <script-args...>
    local envs=()
    while [ "$1" != "--" ]; do envs+=("$1"); shift; done
    shift
    out="$(env -i PATH="$PATH" HOME="$HOME_DIR" AGENTMUX_CEF_PINS_FILE="$TMP/pins.sh" \
        AGENTMUX_CEF_RUNTIME_CACHE_DIR="$CACHE_DIR" AGENTMUX_CEF_SKIP_FETCH=1 \
        CARGO_TARGET_DIR="$TMP/no-target" "${envs[@]}" bash "$SCRIPT" "$@" 2>&1)"
    code=$?
}

echo "resolve-cef-runtime.sh"

# 1. Matching local tree: used, and the reason says it matches the pin.
local_runtime 156.0.8078.129
run --
if [ "$code" = 0 ] && [[ "$out" == *"$HOME_DIR/cef-build"* ]] && [[ "$out" == *"matches pin 156.0.8078.129"* ]]; then
    ok "a local tree matching the pin is used, with its reason"
else
    bad "matching local tree" "code=$code out=$out"
fi

# 2. A cached pin outranks a mismatched local tree.
local_runtime 156.0.8078.88
pin_cache 156.0.8078.129
run --
if [ "$code" = 0 ] && [[ "$out" == *"$CACHE_DIR/cef-linux-x86_64-156.0.8078.129-codecs-r1"* ]] \
    && [[ "$out" == *"not using it"* ]] && [[ "$out" != *"$HOME_DIR/cef-build/chromium_git/chromium/src/out/Release_GN_x64"$'\n'* ]]; then
    ok "a mismatched local tree is not used; the cached pin is"
else
    bad "mismatched local, pin cached" "code=$code out=$out"
fi

# 3. No pin available + mismatched local: a clear refusal, never the stale tree.
rm -rf "$CACHE_DIR" "$HOME_DIR/cef-build"
mkdir -p "$CACHE_DIR"
local_runtime 156.0.8078.88
run --
if [ "$code" = 1 ] && [[ "$out" == *"no usable CEF runtime"* ]] && [[ "$out" == *"156.0.8078.88"* ]] \
    && [[ "$out" == *"156.0.8078.129"* ]] && [[ "$out" == *"unsupported CEF API version"* ]]; then
    ok "no pin + mismatched local tree: refuses with both versions"
else
    bad "mismatched local tree refusal" "code=$code out=$out"
fi

# 4. The explicit opt-in uses the mismatched tree, and warns.
run AGENTMUX_CEF_ALLOW_LOCAL_BUILD=1 --
if [ "$code" = 0 ] && [[ "$out" == *"AGENTMUX_CEF_ALLOW_LOCAL_BUILD"* ]] \
    && [[ "$out" == *"$HOME_DIR/cef-build"* ]]; then
    ok "AGENTMUX_CEF_ALLOW_LOCAL_BUILD=1 uses the local tree with a warning"
else
    bad "opt-in local tree" "code=$code out=$out"
fi

# 5. A local tree is used only when there is no way to get the pin: no pin in
#    the pin file at all means the version guard cannot say it is stale.
printf 'CEF_LINUX_RUNTIME_TAG=""\n' > "$TMP/no-pins.sh"
run AGENTMUX_CEF_PINS_FILE="$TMP/no-pins.sh" --
if [ "$code" = 0 ] && [[ "$out" == *"$HOME_DIR/cef-build"* ]]; then
    ok "with no pin at all, a local tree is still a candidate"
else
    bad "no pin file" "code=$code out=$out"
fi

# 6. No local tree: the pinned cache is used.
rm -rf "$HOME_DIR/cef-build"
pin_cache 156.0.8078.129
run --
if [ "$code" = 0 ] && [[ "$out" == *"$CACHE_DIR/cef-linux-x86_64-156.0.8078.129-codecs-r1"* ]] \
    && [[ "$out" == *"pinned runtime"* ]]; then
    ok "no local tree: the cached pin is used"
else
    bad "no local, pin cached" "code=$code out=$out"
fi

# 7. No local, no pin: the cargo cache matching the pinned major is the fallback,
#    with its provenance warning.
rm -rf "$CACHE_DIR" "$HOME_DIR/cef-build"
mkdir -p "$CACHE_DIR/target"
CARGO_RUNTIME="$CACHE_DIR/target/release/build/cef-dll-sys-abc/out/cef_linux_x86_64"
mkdir -p "$CARGO_RUNTIME"
printf 'libcef 156.0.8078.129\n' > "$CARGO_RUNTIME/libcef.so"
printf 'icu\n' > "$CARGO_RUNTIME/icudtl.dat"
run CARGO_TARGET_DIR="$CACHE_DIR/target" --
if [ "$code" = 0 ] && [[ "$out" == *"cef_linux_x86_64"* ]] && [[ "$out" == *"WARNING"* ]]; then
    ok "no local, no pin: cargo cache fallback, with its warning"
else
    bad "cargo cache fallback" "code=$code out=$out"
fi

# 8. A cargo cache from another major is skipped, not silently bundled.
printf 'libcef 160.0.8195.20\n' > "$CARGO_RUNTIME/libcef.so"
run CARGO_TARGET_DIR="$CACHE_DIR/target" --
if [ "$code" = 1 ] && [[ "$out" == *"skipping"*"160"* ]] && [[ "$out" != *"using cef-dll-sys cargo cache"* ]]; then
    ok "a cargo cache from another CEF major is skipped"
else
    bad "stale cargo cache" "code=$code out=$out"
fi

# 9. Explicit override stays strict: an invalid path is a hard error.
rm -rf "$CACHE_DIR" "$HOME_DIR/cef-build"
mkdir -p "$CACHE_DIR"
run AGENTMUX_CEF_RUNTIME_DIR="$TMP/does-not-exist" --
if [ "$code" = 1 ] && [[ "$out" == *"does not contain libcef.so"* ]]; then
    ok "a set-but-invalid AGENTMUX_CEF_RUNTIME_DIR is a hard error"
else
    bad "invalid override" "code=$code out=$out"
fi

# 10. Fetching the pin unpacks into a temp dir that must be removed (the
#     resolver runs under an EXIT trap; fetch must not hide TMP_DIR in a
#     command-substitution subshell).
rm -rf "$CACHE_DIR" "$HOME_DIR/cef-build" "$TMP/extract-tmp"
mkdir -p "$CACHE_DIR" "$TMP/extract-tmp"
mkdir -p "$TMP/archive-src"
printf 'libcef 156.0.8078.129\n' > "$TMP/archive-src/libcef.so"
printf 'icu\n' > "$TMP/archive-src/icudtl.dat"
tar -czf "$TMP/pinned.tar.gz" -C "$TMP/archive-src" .
printf 'CEF_LINUX_RUNTIME_TAG="cef-linux-x86_64-156.0.8078.129-codecs-r1"\nCEF_LINUX_RUNTIME_SHA256="%s"\n' \
    "$(sha256sum < "$TMP/pinned.tar.gz" | cut -d' ' -f1)" > "$TMP/pins-with-archive.sh"
run TMPDIR="$TMP/extract-tmp" AGENTMUX_CEF_PINS_FILE="$TMP/pins-with-archive.sh" \
    AGENTMUX_CEF_RUNTIME_ARCHIVE="$TMP/pinned.tar.gz" --
if [ "$code" = 0 ] && [[ "$out" == *"pinned runtime"* ]] \
    && [ -z "$(find "$TMP/extract-tmp" -mindepth 1 -print -quit)" ]; then
    ok "fetching the pin removes its extraction temp dir"
else
    bad "fetch temp cleanup" "code=$code out=$out leftover=$(find "$TMP/extract-tmp" -mindepth 1)"
fi

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
