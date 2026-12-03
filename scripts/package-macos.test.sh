#!/usr/bin/env bash
# package-macos.test.sh — tests for the source-map policy and srv's signing
# identifier in scripts/package-macos.sh.
#
# Regression coverage for a real defect: the map-strip block defaulted to
# STRIP_MAPS=1 (strip) on macOS — the opposite of every other platform, and
# of docs/specs/SPEC_PORTABLE_SOURCE_MAPS_2026_06_01.md's own contract
# ("`task package` (local portable) — maps included"). Windows honours
# `${STRIP_MAPS:-0}` in scripts/package.sh; Linux was fixed to match in
# scripts/stage-linux-runtime.sh (#3355, see stage-linux-runtime.test.sh).
# macOS was the last platform out of line, so every local `task package:macos`
# build shipped without maps.
#
# That breaks frontend/log/source-map-resolver.ts, which vite.config.ts emits
# maps for on purpose — a packaged crash could only report
# `index-<hash>.js (190)` plus a 404. It cost hours on the vim/DECRQM freeze
# (docs/retro/retro-xterm-requestmode-minify-freeze-2026-09-17.md).
#
# Usage: bash scripts/package-macos.test.sh   (exit 0 = all pass)

set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$HERE/package-macos.sh"
SIGN_SCRIPT="$HERE/sign-macos-app.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
pass=0; fail=0
ok()  { pass=$((pass+1)); printf '  PASS  %s\n' "$1"; }
bad() { fail=$((fail+1)); printf '  FAIL  %s\n     -> %s\n' "$1" "${2:-}"; }

# Extract the real block so the test cannot drift from the implementation.
BLOCK="$TMP/strip-block.sh"
awk '/^if \[ "\$\{STRIP_MAPS:-0\}" = "1" \]; then$/,/^fi$/' "$SCRIPT" > "$BLOCK"
if [ ! -s "$BLOCK" ]; then
    bad "extract the strip block" "not found — did the guard change shape?"
else
    run_with() { # $1 = STRIP_MAPS value ("" = unset). Prints surviving map count.
        local app="$TMP/run-$RANDOM-$RANDOM/AgentMux.app"
        mkdir -p "$app/Contents/Resources/frontend/assets"
        # A real pair, since the strip block packs the maps first and the pack checks each one.
        printf '//# sourceMappingURL=index-abc.js.map\n' > "$app/Contents/Resources/frontend/assets/index-abc.js"
        printf '{"version":3,"sources":["../src/a.ts"],"names":[],"mappings":"AAAA"}\n' > "$app/Contents/Resources/frontend/assets/index-abc.js.map"
        (
            cd "$HERE/.." || exit 1
            APP="$app"
            OUTDIR="$(dirname "$app")/out"
            VERSION="0.0.0-test"
            if [ -n "$1" ]; then export STRIP_MAPS="$1"; else unset STRIP_MAPS; fi
            # shellcheck disable=SC1090
            . "$BLOCK"
        ) > /dev/null 2>&1
        # `wc -l` alone is not portable here: BSD wc (macOS, where this
        # script actually runs) right-pads its count with leading spaces
        # ("       1"), unlike GNU wc — a bare string comparison against
        # "1"/"0" would silently fail on every count, on the one platform
        # this test exists to cover. `tr -d ' '` normalizes both.
        find "$app/Contents/Resources/frontend" -name '*.map' | wc -l | tr -d ' '
    }

    # Guard the harness itself: with the block removed entirely the map must
    # survive, proving the fixture is wired up and the counts mean something.
    _sanity_app="$TMP/sanity/AgentMux.app"
    mkdir -p "$_sanity_app/Contents/Resources/frontend/assets"
    : > "$_sanity_app/Contents/Resources/frontend/assets/x.js.map"
    if [ "$(find "$_sanity_app/Contents/Resources/frontend" -name '*.map' | wc -l | tr -d ' ')" = "1" ]; then
        ok "harness fixture is wired up (map is findable before any run)"
    else
        bad "harness fixture is wired up" "fixture path is wrong; other results are meaningless"
    fi

    # The default is what local `task package:macos` gets.
    if [ "$(run_with "")" = "1" ]; then
        ok "a local build KEEPS source maps (STRIP_MAPS unset)"
    else
        bad "a local build KEEPS source maps (STRIP_MAPS unset)" \
            "maps were deleted — source-map-resolver.ts will have nothing to read"
    fi

    if [ "$(run_with 0)" = "1" ]; then
        ok "STRIP_MAPS=0 keeps maps"
    else
        bad "STRIP_MAPS=0 keeps maps" "maps deleted despite explicit 0"
    fi

    # Releases must still strip: ~28MB per artifact.
    if [ "$(run_with 1)" = "0" ]; then
        ok "STRIP_MAPS=1 strips maps (release path)"
    else
        bad "STRIP_MAPS=1 strips maps (release path)" "maps survived; release would grow ~28MB"
    fi

    # ...but the maps are not lost: the release path packs them into the macOS maps archive first (as Windows does),
    # and only that run does. The two runs before it, which keep their maps, make no archive.
    archives="$(find "$TMP" -name 'AgentMux_0.0.0-test_macos-frontend-maps.tar.xz' | wc -l | tr -d ' ')"
    if [ "$archives" = "1" ] && [ "$(find "$TMP" -name 'AgentMux_0.0.0-test_macos-frontend-maps.tar.xz' -exec tar -tJf {} \; | grep -c 'index-abc.js.map')" = "1" ]; then
        ok "STRIP_MAPS=1 packs the maps into the macOS maps archive before stripping them"
    else
        bad "STRIP_MAPS=1 packs the maps into the macOS maps archive before stripping them" "archives found: $archives (want exactly 1, holding index-abc.js.map)"
    fi
fi

# The macOS release task must opt in, or releases silently start shipping
# maps — the exact regression that motivated this fix (package:release:macos
# never set STRIP_MAPS=1 at all, unlike Windows's package:release and every
# package:release:linux* variant).
TASKFILE="$HERE/../Taskfile.yml"
if grep -q "STRIP_MAPS=1 RELEASE_CHANNEL=stable AGENTMUX_STABLE_BUNDLE_ID=1 bash scripts/package-macos.sh" "$TASKFILE"; then
    ok "package:release:macos sets STRIP_MAPS=1"
else
    bad "package:release:macos sets STRIP_MAPS=1" "release DMGs would ship with source maps"
fi

# The release build job must strip too (its command line does not go through the Taskfile) and hand the maps archive to the
# release as an artifact of its own, which scripts/release-collect-files.sh takes from nowhere else.
WORKFLOW="$HERE/../.github/workflows/build-macos.yml"
if grep -q "STRIP_MAPS=1 REQUIRE_REMOTE_HELPERS=1 RELEASE_CHANNEL=stable AGENTMUX_STABLE_BUNDLE_ID=1 bash scripts/package-macos.sh --unsigned-app" "$WORKFLOW" \
    && grep -q "name: macos-frontend-maps" "$WORKFLOW"; then
    ok "the release build job strips the maps and uploads macos-frontend-maps"
else
    bad "the release build job strips the maps and uploads macos-frontend-maps" "the DMG would ship ~53MB of source maps, or the maps would never reach the release"
fi

# The GL libs are the framework's own: no second copy next to the host exe or in a helper app (about 48 MB, never loaded),
# and a lib that only dist/cef holds stops the build.
if ! grep -qE 'cp "\$f" "\$APP/Contents/MacOS/"|cp "\$f" "\$ha/Contents/MacOS/"' "$SCRIPT" \
    && grep -q 'is in dist/cef but not in the CEF framework' "$SCRIPT"; then
    ok "the GL libs are not copied outside the CEF framework, and one that would be lost stops the build"
else
    bad "the GL libs are not copied outside the CEF framework" "a copy next to the host exe or in a helper app is back (about 48 MB), or the guard is gone"
fi

# One CEF helper app, the one browser_subprocess_path names; the four per-type copies (about 38 MB) were never started.
if grep -q '^HELPER_NAMES=("AgentMux Helper")$' "$SCRIPT" && grep -q 'join("AgentMux Helper.app")' "$HERE/../crates/cef/src/lib.rs"; then
    ok "the app holds one CEF helper app, and the host's browser_subprocess_path names it"
else
    bad "the app holds one CEF helper app" "the helper list changed, or the host no longer points CEF at AgentMux Helper.app"
fi

# The guard looks at the framework's public Libraries path, which a flat framework (cef-dll-sys cache, no Versions/) and a
# versioned one (Libraries -> Versions/Current/Libraries) both have; Versions/A/Libraries would abort a flat one.
if grep -q 'Chromium Embedded Framework.framework/Libraries/\$(basename' "$SCRIPT" && ! grep -q 'Versions/A/Libraries/\$(basename' "$SCRIPT"; then
    ok "the GL-lib guard checks the framework's public Libraries path"
else
    bad "the GL-lib guard checks the framework's public Libraries path" "a flat framework would abort the build"
fi

# srv signs as the fixed identifier ai.agentmux.srv, whatever the version. srv is the only
# process that reads the Keychain, and a Keychain item trusts an app by its designated
# requirement, which includes the identifier: with the version in it, "Always Allow" never
# carried over and every new version asked for the login keychain on first launch
# (retro-keychain-prompt-recurs-per-build-identity-2026-08-21.md). srv lives in its own helper
# app now (`$SRV_APP_BIN/agentmux-srv`). Run the signing script's real srv signing line, ad hoc, on two
# copies built under different versions: both must come out the same. (The signing moved out of
# package-macos.sh into sign-macos-app.sh, which the release workflow's signing job runs.)
SIGN_LINE="$(grep -E '^"\$\{SIGN\[@\]\}" --identifier ai\.agentmux\.srv .*"\$SRV_APP_BIN/agentmux-srv"$' "$SIGN_SCRIPT")"
if [ -z "$SIGN_LINE" ]; then
    bad "extract srv's signing line" "not found — did the signing step change shape?"
elif ! command -v codesign > /dev/null 2>&1; then
    printf '  SKIP  srv signing identifier (no codesign; macOS only)\n'
else
    srv_identifier() { # $1 = version of the build. Prints the signed identifier.
        local app="$TMP/sign-$1/AgentMux Server.app"
        local bin="$app/Contents/MacOS"
        mkdir -p "$bin"
        cp /usr/bin/true "$bin/agentmux-srv"
        # shellcheck disable=SC2034  # both are read by the eval'd signing line
        (
            SRV_APP_BIN="$bin"
            ENTITLEMENTS="$HERE/../build/entitlements.mac.plist"
            SIGN=(codesign --force --sign -)
            eval "$SIGN_LINE"
        ) > /dev/null 2>&1
        codesign -dv "$bin/agentmux-srv" 2>&1 | sed -n 's/^Identifier=//p'
    }
    id_a="$(srv_identifier 0.0.1)"
    id_b="$(srv_identifier 0.0.2)"
    if [ "$id_a" = "ai.agentmux.srv" ] && [ "$id_b" = "ai.agentmux.srv" ]; then
        ok "srv signs as ai.agentmux.srv whatever its version"
    else
        bad "srv signs as ai.agentmux.srv whatever its version" \
            "got '$id_a' and '$id_b' — each version is a new app to the Keychain"
    fi
fi

# The release's order: the unsigned app is the build job's whole output, and the signing steps
# run in the order that puts a ticket on the app before the DMG is made from it. These read the
# scripts' text, so a reordering that would ship an app without its own ticket fails here.
if grep -q -- '--unsigned-app' "$SCRIPT" && grep -qE '^if \[ "\$UNSIGNED_APP" = "1" \]; then$' "$SCRIPT"; then
    ok "package-macos.sh has an --unsigned-app stage that stops before any signing"
else
    bad "package-macos.sh has an --unsigned-app stage" "the release build job relies on it"
fi
unsigned_at="$(grep -n 'exit 0' "$SCRIPT" | head -1 | cut -d: -f1)"
sign_at="$(grep -n 'sign-macos-app.sh' "$SCRIPT" | grep -v '^[0-9]*:#' | head -1 | cut -d: -f1)"
if [ -n "$unsigned_at" ] && [ -n "$sign_at" ] && [ "$unsigned_at" -lt "$sign_at" ]; then
    ok "the unsigned stage ends before the signing call"
else
    bad "the unsigned stage ends before the signing call" "exit at line '${unsigned_at:-none}', sign at '${sign_at:-none}'"
fi
app_at="$(grep -n 'notarize-macos.sh" app' "$SCRIPT" | head -1 | cut -d: -f1)"
dmg_at="$(grep -n 'make-macos-dmg.sh' "$SCRIPT" | grep -v '^[0-9]*:#' | head -1 | cut -d: -f1)"
if [ -n "$app_at" ] && [ -n "$dmg_at" ] && [ "$app_at" -lt "$dmg_at" ]; then
    ok "the app is notarized and stapled before the DMG is made"
else
    bad "the app is notarized and stapled before the DMG is made" "app at '${app_at:-none}', DMG at '${dmg_at:-none}'"
fi

# The release workflow states the id it expects, as a literal, in both the build step and the signing step, so the
# identity check does not depend on the channel variable it is guarding.
WORKFLOW="$HERE/../.github/workflows/build-macos.yml"
n="$(grep -c '^ *AGENTMUX_EXPECT_BUNDLE_ID: ai.agentmux.stable$' "$WORKFLOW" || true)"
if [ "$n" -ge 2 ]; then
    ok "the release workflow sets AGENTMUX_EXPECT_BUNDLE_ID in the build and signing steps"
else
    bad "the release workflow sets AGENTMUX_EXPECT_BUNDLE_ID in the build and signing steps" "found $n, wanted 2"
fi

# ── The pieces: --only, PREBUILT_*, and which release job asks the broker for what ───────────────────────────────────
# A piece is built by itself (--only), packed as a tar of repo-relative paths, and taken back by the assembling run.
if out="$(bash "$SCRIPT" --only bogus "$TMP/x" 2>&1)"; then
    bad "--only refuses a piece it does not know" "it ran"
elif printf '%s' "$out" | grep -q -- '--only takes srv, host or helpers'; then
    ok "--only refuses a piece it does not know"
else
    bad "--only refuses a piece it does not know" "$out"
fi

FNS="$TMP/pieces-fns.sh"
awk '/^pack\(\) \{/,/^\}/ {print} /^unpack\(\) \{/,/^\}/ {print}' "$SCRIPT" > "$FNS"
if [ "$(grep -c '^pack() {\|^unpack() {' "$FNS")" != 2 ]; then
    bad "pack and unpack are found in the script" "did the functions change shape?"
else
    src="$TMP/src"; dst="$TMP/dst"; mkdir -p "$src/dist/bin" "$src/target/release" "$dst"
    printf 'srv' > "$src/dist/bin/agentmux-srv-1.0.0-darwin.arm64"; chmod 755 "$src/dist/bin/agentmux-srv-1.0.0-darwin.arm64"
    printf 'mcp' > "$src/target/release/agentmux-mcp"
    (cd "$src" && OUTDIR="$TMP/out" && . "$FNS" && pack macos-t.tar dist/bin/agentmux-srv-1.0.0-darwin.arm64 target/release/agentmux-mcp) > /dev/null 2>&1
    (cd "$dst" && . "$FNS" && unpack "$TMP/out/macos-t.tar") > /dev/null 2>&1
    # The mode is compared with the source's own: a file system that keeps no execute bit (Windows) gives the same on both sides.
    isx() { if [ -x "$1" ]; then echo x; else echo -; fi; }
    if [ "$(cat "$dst/dist/bin/agentmux-srv-1.0.0-darwin.arm64" 2> /dev/null)" = srv ] \
        && [ "$(isx "$dst/dist/bin/agentmux-srv-1.0.0-darwin.arm64")" = "$(isx "$src/dist/bin/agentmux-srv-1.0.0-darwin.arm64")" ] \
        && [ "$(cat "$dst/target/release/agentmux-mcp" 2> /dev/null)" = mcp ]; then
        ok "a packed piece comes back where the packaging looks for it, with its mode"
    else
        bad "a packed piece comes back where the packaging looks for it, with its mode" "$(find "$dst" -type f 2>&1 | head -5)"
    fi
    if (cd "$dst" && . "$FNS" && unpack "$TMP/out/not-there.tar") > /dev/null 2>&1; then
        bad "a prebuilt piece that is missing stops the build" "it went on"
    else
        ok "a prebuilt piece that is missing stops the build"
    fi
fi

# Remote helpers taken from another job are checked where they are put in the app, as the building script checks its own.
if awk '/PREBUILT_HELPERS:-/ {f=1} f && /check-remote-helpers.sh dist\/remote/ {print "y"; exit} /^else$/ && f {exit}' "$SCRIPT" | grep -q y; then
    ok "prebuilt remote helpers are checked (versions, formats, Rosetta run) before they are packaged"
else
    bad "prebuilt remote helpers are checked (versions, formats, Rosetta run) before they are packaged" "no check-remote-helpers.sh call after the unpack"
fi

# The broker counts one grant of each entry per run: exactly one job asks for each, and it is the one that needs it.
job_of() { # <entry> -> the job whose steps ask for it
    awk -v e="entry: $1" '/^  [a-z]+:$/ {job=$1} index($0, e) {print job}' "$WORKFLOW" | tr -d ':' | tr '\n' ' ' | sed 's/ *$//'
}
# The Google secret: the srv job, or the build job when the ref predates the pieces (then the srv job is skipped): never both.
if [ "$(job_of ci-google-macos)" = "srv build" ] && [ "$(job_of ci-cef-macos)" = "build" ]     && [ "$(grep -c "^    if: needs.gate.outputs.pieces == 'true'$" "$WORKFLOW")" = 3 ]     && awk '/^  build:/ {f=1} f && /entry: ci-google-macos/ {print p} {p=$0}' "$WORKFLOW" | head -1 | grep -q .     && [ "$(awk '/^  build:/ {f=1} f && /Ask the actions broker for the Google client secret/ {g=1} g && /if: needs.gate.outputs.pieces != .true./ {print "y"; exit}' "$WORKFLOW")" = y ]; then
    ok "the Google secret is asked for by one of the srv and build jobs (never both) and the CEF token by the build job alone"
else
    bad "the Google secret is asked for by one of the srv and build jobs (never both) and the CEF token by the build job alone" "google: '$(job_of ci-google-macos)', cef: '$(job_of ci-cef-macos)'"
fi
# A ref from before the pieces is built whole by the build job: its packager is told by the gate, and the piece jobs wait for that.
if grep -q "pieces: \${{ steps.pin.outputs.pieces }}" "$WORKFLOW" && grep -q "grep -q -- '--only srv' scripts/package-macos.sh" "$WORKFLOW"; then
    ok "the gate says whether the commit's packager knows the pieces"
else
    bad "the gate says whether the commit's packager knows the pieces" "no pieces output, or no check of the packager"
fi
if grep -q '^    needs: \[gate, srv, host, helpers\]$' "$WORKFLOW" \
    && [ "$(grep -c 'PREBUILT_\(SRV\|HOST\|HELPERS\): ' "$WORKFLOW")" = 3 ] \
    && [ "$(grep -c '^ *WANT_\(SRV\|HOST\|HELPERS\): \${{ needs\.' "$WORKFLOW")" = 3 ]; then
    ok "the build job waits for the three pieces and checks each against its job's digest"
else
    bad "the build job waits for the three pieces and checks each against its job's digest" "needs, PREBUILT_ or WANT_ lines changed"
fi

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
