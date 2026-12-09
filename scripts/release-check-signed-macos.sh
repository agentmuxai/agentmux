#!/usr/bin/env bash
# The release's check that every macOS program it is about to publish is signed by us and notarized.
#
# Usage:  release-check-signed-macos.sh --headless <agentmux-headless-*-macos-*.tar.gz>... [--dmg <AgentMux_*.dmg>]
#   EXPECTED_TEAM_ID  the Apple team that must have signed them (the repository variable APPLE_TEAM_ID)
#
# Headless: each tarball is unpacked, and every program in its bin/ must carry a Developer ID Application signature of our team
# with the hardened runtime (agentmux-srv with the fixed identifier ai.agentmux.srv), verify strictly, and read to Gatekeeper as a notarized Developer ID program (a bare program carries
# no stapled ticket, so Gatekeeper asks Apple, which can be a moment late: five tries).
# DMG: the disk image is signed by our team, stapled and accepted, and the app in it is signed by our team, verifies with its
# whole bundle (--deep), is stapled and reads as notarized: what a person who downloads it meets.
#
# Exit: 0 every program passed; 1 one did not (each is named with ::error::); 2 bad arguments.
# Run on a macOS runner; it reads only, and holds no credential.
set -euo pipefail

TEAM="${EXPECTED_TEAM_ID:-}"
tarballs=()
dmg=""
while [ $# -gt 0 ]; do
    case "$1" in
        --headless) tarballs+=("${2:?--headless needs a file}"); shift 2 ;;
        --dmg) dmg="${2:?--dmg needs a file}"; shift 2 ;;
        *) echo "usage: release-check-signed-macos.sh --headless <tar.gz>... [--dmg <dmg>]" >&2; exit 2 ;;
    esac
done
[ "${#tarballs[@]}" -gt 0 ] || [ -n "$dmg" ] || { echo "nothing to check: give --headless and/or --dmg" >&2; exit 2; }
[[ "$TEAM" =~ ^[A-Z0-9]{10}$ ]] || { echo "::error::EXPECTED_TEAM_ID is not an Apple team id"; exit 1; }

failed=0
fail() { echo "::error::$1"; failed=$((failed + 1)); }
team_of() { codesign -dv --verbose=2 "$1" 2>&1 | sed -n 's/^TeamIdentifier=//p'; }

work="$(mktemp -d "${TMPDIR:-/tmp}/agentmux-check-signed.XXXXXX")"
mnt=""
cleanup() {
    [ -z "$mnt" ] || hdiutil detach "$mnt" > /dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT

# `${tarballs[@]+...}`: an empty array is an unbound variable to the bash 3.2 of a macOS runner under `set -u`.
for tarball in ${tarballs[@]+"${tarballs[@]}"}; do
    name="$(basename "$tarball")"
    dir="$work/$name.d"
    mkdir -p "$dir"
    tar -xzf "$tarball" -C "$dir"
    # Every file in bin/ is a program: a signature is asked of each, so a program added later cannot be missed.
    found=0
    for f in "$dir"/*/bin/*; do
        [ -f "$f" ] || continue
        found=$((found + 1))
        prog="$name: $(basename "$f")"
        info="$(codesign -dvv "$f" 2>&1 || true)"
        if ! echo "$info" | grep -q "Authority=Developer ID Application"; then fail "$prog is not signed with a Developer ID certificate"; continue; fi
        if [ "$(echo "$info" | sed -n 's/^TeamIdentifier=//p')" != "$TEAM" ]; then fail "$prog is not signed by our team"; continue; fi
        if ! echo "$info" | grep -q "flags=0x[0-9a-f]*(.*runtime"; then fail "$prog is not signed with the hardened runtime"; continue; fi
        # macOS keys the Local Network permission to the program's signing identity: a fixed identifier keeps the person's grant
        # across upgrades, where the linker's ad-hoc one (agentmux_srv-<hash>) is a new program for every build.
        if [ "$(basename "$f")" = agentmux-srv ] && [ "$(echo "$info" | sed -n 's/^Identifier=//p')" != ai.agentmux.srv ]; then fail "$prog does not carry the fixed identifier ai.agentmux.srv (it has '$(echo "$info" | sed -n 's/^Identifier=//p')')"; continue; fi
        # and against the requirement of a Developer ID Application certificate of our team (the server: with its identifier too)
        req='anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = "'"$TEAM"'"'
        [ "$(basename "$f")" != agentmux-srv ] || req='identifier "ai.agentmux.srv" and '"$req"
        if ! codesign --verify --strict -R "=$req" "$f"; then fail "$prog does not verify against our team's Developer ID requirement"; continue; fi
        ok=no
        for _ in 1 2 3 4 5; do
            out="$(spctl -a -vvv -t open --context context:primary-signature "$f" 2>&1 || true)"
            echo "$out" >&2
            if [[ "$out" == *"source=Notarized Developer ID"* ]]; then ok=yes; break; fi
            sleep 20
        done
        [ "$ok" = yes ] || fail "$prog is not a notarized Developer ID program to Gatekeeper after five tries"
    done
    [ "$found" -ge 4 ] || fail "$name has $found programs in bin/, not the four of a Headless package"
    # The app that stands for AgentMux Headless in the Local Network list, when the package carries it: signed by our team with
    # its fixed identifier and the hardened runtime, stapled, and a notarized Developer ID app to Gatekeeper.
    for app in "$dir"/*/"AgentMux Headless.app"; do
        [ -d "$app" ] || continue
        a="$name: AgentMux Headless.app"
        info="$(codesign -dvv "$app" 2>&1 || true)"
        if [ "$(echo "$info" | sed -n 's/^TeamIdentifier=//p')" != "$TEAM" ]; then fail "$a is not signed by our team"; continue; fi
        if [ "$(echo "$info" | sed -n 's/^Identifier=//p')" != ai.agentmux.headless ]; then fail "$a does not carry the identifier ai.agentmux.headless"; continue; fi
        if ! echo "$info" | grep -q "flags=0x[0-9a-f]*(.*runtime"; then fail "$a is not signed with the hardened runtime"; continue; fi
        if ! codesign --verify --deep --strict "$app"; then fail "$a does not verify, with its whole bundle"; continue; fi
        if ! xcrun stapler validate "$app"; then fail "$a has no stapled notarization ticket"; continue; fi
        out="$(spctl -a -t exec -vv "$app" 2>&1 || true)"
        echo "$out" >&2
        [[ "$out" == *"source=Notarized Developer ID"* ]] || fail "$a is not a notarized Developer ID app to Gatekeeper"
    done
done

if [ -n "$dmg" ]; then
    name="$(basename "$dmg")"
    [ "$(team_of "$dmg")" = "$TEAM" ] || fail "$name is not signed by our team"
    xcrun stapler validate "$dmg" || fail "$name has no stapled notarization ticket"
    codesign --verify --strict "$dmg" || fail "$name does not verify"
    mnt="$work/mount"
    mkdir -p "$mnt"
    hdiutil attach "$dmg" -nobrowse -readonly -noautoopen -mountpoint "$mnt" > /dev/null
    shopt -s nullglob
    apps=("$mnt"/*.app)
    [ "${#apps[@]}" = 1 ] || fail "$name holds ${#apps[@]} apps, not one"
    for app in "${apps[@]}"; do
        a="$name: $(basename "$app")"
        [ "$(team_of "$app")" = "$TEAM" ] || fail "$a is not signed by our team"
        xcrun stapler validate "$app" || fail "$a has no stapled notarization ticket"
        codesign --verify --deep --strict "$app" || fail "$a does not verify, with its whole bundle"
        out="$(spctl -a -t exec -vv "$app" 2>&1 || true)"
        echo "$out" >&2
        [[ "$out" == *"source=Notarized Developer ID"* ]] || fail "$a is not a notarized Developer ID app to Gatekeeper"
    done
fi

[ "$failed" = 0 ] || { echo "::error::$failed macOS program(s) are not signed and notarized as they should be"; exit 1; }
echo "every macOS program checked is signed by team $TEAM and notarized"
