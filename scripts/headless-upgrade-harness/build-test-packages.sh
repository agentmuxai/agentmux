#!/usr/bin/env bash
# Build the two test-only Headless packages the harness's `built` cases use, and the key they are signed with.
#
#   scripts/headless-upgrade-harness/build-test-packages.sh <out-folder>
#
# V is the workspace version, W the patch after it. Each is `cargo build -p agentmux-srv --features test-release-source` (a test-only
# build: it reads its release from a local origin, signed by a key made here; the release gate refuses that feature) packaged as
# <out>/agentmux-headless-<version>-linux-x64.tar.gz with bin/agentmux, bin/agentmux-srv, a one-line web/index.html and VERSION.
# <out>/key and <out>/other-key hold the run's two keys. The workspace version is edited for the second build and put back at the end.
# Test-only builds are never published and never leave this machine.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
OUT="${1:?usage: build-test-packages.sh <out-folder>}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
ORIGIN="${TEST_RELEASE_ORIGIN:-http://127.0.0.1:47391}"
THUMB=0000000000000000000000000000000000000000

V="$(awk '/^\[workspace.package\]/{p=1;next} p&&/^version *=/{gsub(/[" ]|version=/,"");sub(/^version=?/,"");print;exit}' Cargo.toml | tr -d '=' )"
[[ "$V" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "build-test-packages: cannot read the workspace version (got '$V')" >&2; exit 1; }
W="${V%.*}.$(( ${V##*.} + 1 ))"
echo "building $V and $W"

node scripts/test-release/make-key.mjs --out "$OUT/key" --thumbprint "$THUMB"
node scripts/test-release/make-key.mjs --out "$OUT/other-key" --thumbprint "$THUMB"
export AGENTMUX_TEST_RELEASE_ORIGIN="$ORIGIN"
export AGENTMUX_TEST_RELEASE_KEY_FILE="$OUT/key/release-key.bin"

# The workspace version is edited for the second build: keep the files as they were (with any uncommitted change of yours)
# and put exactly those back, whatever happens.
ASIDE="$(mktemp -d)"
cp Cargo.toml Cargo.lock "$ASIDE/"
restore() { cp "$ASIDE/Cargo.toml" "$ASIDE/Cargo.lock" . 2>/dev/null || true; rm -rf "$ASIDE"; }
trap restore EXIT

pack() { # version
    local ver="$1" top="agentmux-headless-$1-linux-x64"
    rm -rf "$OUT/pkg-$ver" && mkdir -p "$OUT/pkg-$ver/$top/bin" "$OUT/pkg-$ver/$top/web"
    cp target/debug/agentmux target/debug/agentmux-srv "$OUT/pkg-$ver/$top/bin/"
    echo '<!doctype html><title>AgentMux test package</title>' > "$OUT/pkg-$ver/$top/web/index.html"
    printf '%s\n' "$ver" > "$OUT/pkg-$ver/$top/VERSION"
    tar -czf "$OUT/$top.tar.gz" -C "$OUT/pkg-$ver" "$top"
}

cargo build -p agentmux-srv --features test-release-source
pack "$V"

# The second build says its own version: the new program must report W.
sed -i "0,/^version = \"$V\"/s//version = \"$W\"/" Cargo.toml
grep -q "^version = \"$W\"" Cargo.toml || { echo "build-test-packages: could not set the workspace version to $W" >&2; exit 1; }
cargo build -p agentmux-srv --features test-release-source
pack "$W"

printf '%s\n%s\n' "$V" "$W" > "$OUT/versions"
echo "built: $OUT/agentmux-headless-$V-linux-x64.tar.gz and $OUT/agentmux-headless-$W-linux-x64.tar.gz"
