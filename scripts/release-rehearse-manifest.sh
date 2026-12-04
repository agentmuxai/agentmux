#!/usr/bin/env bash
# The manifest step of a release, rehearsed: build the manifest and the envelope over a folder of files, sign the envelope with a
# key made here and thrown away, and check what the app checks (the signature, the SSH signature, the tag, every file against the
# manifest and nothing else in it). It is the sign-release job's "Build the manifest and the envelope" and "Check what was signed"
# steps with a local key in place of the signing service: nothing is signed with a real key, nothing is uploaded or published.
#
# Usage:  release-rehearse-manifest.sh <files directory> <tag> <work directory>
# Used by release-rehearsal.yml (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md item 8).
set -euo pipefail

FILES="${1:-}"
TAG="${2:-}"
WORK="${3:-}"
[ -d "$FILES" ] && [[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] && [ -n "$WORK" ] || { echo "usage: release-rehearse-manifest.sh <files directory> <tag like v0.60.57> <work directory>" >&2; exit 1; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="${TAG#v}"
ID=rehearsal

mkdir -p "$WORK"
node "$HERE/release-manifest.mjs" build --dir "$FILES" --tag "$TAG" --out "$WORK/manifest"
openssl genpkey -algorithm ed25519 -out "$WORK/key.pem" 2> /dev/null
node "$HERE/release-manifest.mjs" sign-key --envelope "$WORK/manifest/AgentMux-${VERSION}-envelope.json" --private-key "$WORK/key.pem" --id "$ID" \
    --out "$WORK/manifest/AgentMux-${VERSION}-envelope.json.sig" --sshsig-out "$WORK/manifest/AgentMux-${VERSION}-envelope.json.sshsig"
# The raw 32 bytes of the public key, base64: the form the checker takes.
PUB="$(openssl pkey -in "$WORK/key.pem" -pubout -outform DER | tail -c 32 | base64 | tr -d '\n')"
node "$HERE/release-manifest.mjs" verify --dir "$WORK/manifest" --tag "$TAG" --id "$ID" --public-key "$PUB" --files "$FILES"
rm -f "$WORK/key.pem"
