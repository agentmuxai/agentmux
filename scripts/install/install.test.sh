#!/bin/bash
# Tests for scripts/install/install.sh: dry runs for each platform, the refusals, and the download checks
# against a signed manifest made here with a throwaway Ed25519 key. Needs OpenSSL 3 and node (for the key-sync check).
# Run:  bash scripts/install/install.test.sh   (from anywhere)
set -u

HERE="$(cd "$(dirname "$0")" && pwd)"
SCRIPT="$HERE/install.sh"
REPO_ROOT="$(cd "$HERE/../.." && pwd)"
W="$(mktemp -d)"
trap 'rm -rf "$W"' EXIT
FAILS=0
# The tests name the shell startup folders themselves: a runner that has these set must not move where the installer writes.
unset ZDOTDIR XDG_CONFIG_HOME

pass() { echo "ok   - $1"; }
# Portable: GNU sed -i and sha256sum are not on a stock Mac (BSD sed reads the next word as a backup suffix).
sha256_hex() { # the file on stdin
    if command -v sha256sum > /dev/null 2>&1; then
        sha256sum | cut -d ' ' -f 1
    else
        shasum -a 256 | cut -d ' ' -f 1
    fi
}
sed_inplace() { # <sed expression> <file>
    sed "$1" "$2" > "$2.tmp" && mv "$2.tmp" "$2"
}
fail() { echo "FAIL - $1"; FAILS=$((FAILS + 1)); }
# expect <name> <expected exit> <must contain, or empty> <command...>
expect() {
    name="$1"; code="$2"; want="$3"; shift 3
    out="$("$@" 2>&1)"; got=$?
    if [ "$got" != "$code" ]; then fail "$name (exit $got, wanted $code): $out"; return; fi
    if [ -n "$want" ] && ! printf '%s' "$out" | grep -qF -- "$want"; then fail "$name (missing '$want'): $out"; return; fi
    pass "$name"
}
refuses_to_contain() { # <name> <text> <command...>
    name="$1"; bad="$2"; shift 2
    out="$("$@" 2>&1)"
    if printf '%s' "$out" | grep -qF -- "$bad"; then fail "$name (contains '$bad'): $out"; else pass "$name"; fi
}

for SH in sh bash dash; do
    command -v "$SH" > /dev/null 2>&1 || continue
    echo "== $SH =="
    "$SH" -n "$SCRIPT" && pass "$SH parses the script" || fail "$SH parses the script"

    expect "--help" 0 "Usage: install.sh" "$SH" "$SCRIPT" --help
    expect "unknown option" 1 "unknown option" "$SH" "$SCRIPT" --nope
    expect "bad --version" 1 "--version must look like" "$SH" "$SCRIPT" --version "1;rm -rf /"
    expect "bad --method" 1 "--method is" "$SH" "$SCRIPT" --method magic

    export AGENTMUX_INSTALL_ROOT="$W/empty-root"
    mkdir -p "$AGENTMUX_INSTALL_ROOT"
    export HOME="$W/home"
    mkdir -p "$HOME"

    # Linux, by package manager
    export AGENTMUX_INSTALL_OS=Linux AGENTMUX_INSTALL_ARCH=x86_64
    AGENTMUX_INSTALL_PM=apt expect "linux apt dry run" 0 "+ fetch https://packages.agentmux.ai/agentmux.sources -> /etc/apt/sources.list.d/agentmux.sources" "$SH" "$SCRIPT" --dry-run --no-launch
    AGENTMUX_INSTALL_PM=apt expect "linux apt installs the package" 0 "apt-get install -y agentmux" "$SH" "$SCRIPT" --dry-run --no-launch
    AGENTMUX_INSTALL_PM=apt expect "linux apt keyring" 0 "/usr/share/keyrings/agentmux-archive-keyring.gpg" "$SH" "$SCRIPT" --dry-run --no-launch
    AGENTMUX_INSTALL_PM=dnf expect "linux dnf dry run" 0 "dnf install -y agentmux" "$SH" "$SCRIPT" --dry-run --no-launch
    AGENTMUX_INSTALL_PM=dnf expect "linux dnf repo file" 0 "-> /etc/yum.repos.d/agentmux.repo" "$SH" "$SCRIPT" --dry-run --no-launch
    AGENTMUX_INSTALL_PM=zypper expect "linux zypper dry run" 0 "zypper --non-interactive install -y agentmux" "$SH" "$SCRIPT" --dry-run --no-launch
    AGENTMUX_INSTALL_PM=apt expect "package-manager method names a version note" 0 "--version is not used" "$SH" "$SCRIPT" --dry-run --no-launch --version 0.60.14
    AGENTMUX_INSTALL_PM=apt expect "package-manager mode ends with done" 0 "done" "$SH" "$SCRIPT" --dry-run --no-launch

    # Linux, no package manager: the portable download (a version is given, so no network is needed for a dry run)
    AGENTMUX_INSTALL_PM=none expect "linux portable dry run" 0 "AgentMux_0.60.14_amd64-portable.tar.xz" "$SH" "$SCRIPT" --dry-run --no-launch --version 0.60.14 --method download
    AGENTMUX_INSTALL_PM=apt expect "--method package-manager with none" 1 "no supported package manager" env AGENTMUX_INSTALL_PM=none "$SH" "$SCRIPT" --dry-run --method package-manager

    # Platforms with no build
    AGENTMUX_INSTALL_ARCH=aarch64 expect "linux arm64 has no build" 1 "no arm64 Linux build" "$SH" "$SCRIPT" --dry-run
    AGENTMUX_INSTALL_OS=Darwin AGENTMUX_INSTALL_ARCH=x86_64 expect "intel mac has no build" 1 "no Intel Mac build" "$SH" "$SCRIPT" --dry-run
    AGENTMUX_INSTALL_OS=MINGW64_NT expect "windows points at install.ps1" 1 "install.ps1" "$SH" "$SCRIPT" --dry-run
    AGENTMUX_INSTALL_OS=FreeBSD expect "unknown system" 1 "unsupported system" "$SH" "$SCRIPT" --dry-run

    # macOS, with no brew cask: the dmg
    AGENTMUX_INSTALL_OS=Darwin AGENTMUX_INSTALL_ARCH=arm64 expect "macos dmg dry run" 0 "AgentMux_0.60.14_arm64.dmg" "$SH" "$SCRIPT" --dry-run --no-launch --version 0.60.14 --method download

    # Already installed: nothing changes, exit 0
    mkdir -p "$W/root-linux/opt/agentmux"
    AGENTMUX_INSTALL_ROOT="$W/root-linux" AGENTMUX_INSTALL_PM=apt expect "linux already installed" 0 "already installed" "$SH" "$SCRIPT" --no-launch
    AGENTMUX_INSTALL_ROOT="$W/root-linux" AGENTMUX_INSTALL_PM=apt refuses_to_contain "linux already installed runs nothing" "+ " "$SH" "$SCRIPT" --no-launch
    AGENTMUX_INSTALL_ROOT="$W/root-linux" AGENTMUX_INSTALL_PM=apt expect "--force installs over it" 0 "apt-get install -y agentmux" "$SH" "$SCRIPT" --dry-run --no-launch --force
    mkdir -p "$W/root-mac/Applications/AgentMux.app"
    AGENTMUX_INSTALL_ROOT="$W/root-mac" AGENTMUX_INSTALL_OS=Darwin AGENTMUX_INSTALL_ARCH=arm64 expect "macos already installed" 0 "/Applications/AgentMux.app" "$SH" "$SCRIPT" --no-launch

    # The server package: all four platforms, from the signed release, and what the desktop install does not touch
    AGENTMUX_INSTALL_PM=apt expect "server dry run, linux x64" 0 "agentmux-headless-0.60.14-linux-x64.tar.gz" "$SH" "$SCRIPT" --headless --dry-run --version 0.60.14
    AGENTMUX_INSTALL_ARCH=aarch64 expect "server dry run, linux arm64" 0 "agentmux-headless-0.60.14-linux-arm64.tar.gz" "$SH" "$SCRIPT" --headless --dry-run --version 0.60.14
    AGENTMUX_INSTALL_OS=Darwin AGENTMUX_INSTALL_ARCH=arm64 expect "server dry run, macos arm64" 0 "agentmux-headless-0.60.14-macos-arm64.tar.gz" "$SH" "$SCRIPT" --headless --dry-run --version 0.60.14
    AGENTMUX_INSTALL_OS=Darwin AGENTMUX_INSTALL_ARCH=x86_64 expect "the server has no Intel Mac package: refused up front" 1 "no Intel Mac Headless package" "$SH" "$SCRIPT" --headless --dry-run --version 0.60.14
    AGENTMUX_INSTALL_OS=Darwin AGENTMUX_INSTALL_ARCH=x86_64 refuses_to_contain "the Intel Mac refusal comes before any download or plan" "+ " "$SH" "$SCRIPT" --headless --dry-run --version 0.60.14
    AGENTMUX_INSTALL_OS=Darwin AGENTMUX_INSTALL_ARCH=x86_64 expect "the Intel Mac refusal needs no network (no version given)" 1 "no Intel Mac Headless package" "$SH" "$SCRIPT" --headless --dry-run
    expect "server dry run links the program under both names" 0 "/.local/bin/agentmux-headless" "$SH" "$SCRIPT" --headless --dry-run --version 0.60.14
    expect "--server still works, under the new package name" 0 "agentmux-headless-0.60.14-linux-x64.tar.gz" "$SH" "$SCRIPT" --server --dry-run --version 0.60.14
    expect "server dry run with --setup runs setup" 0 "agentmux-headless setup --yes --no-open" "$SH" "$SCRIPT" --headless --setup --dry-run --version 0.60.14
    AGENTMUX_INSTALL_ROOT="$W/root-linux" AGENTMUX_INSTALL_PM=apt expect "an installed desktop app does not stop the server install" 0 "agentmux-headless-0.60.14-linux-x64.tar.gz" "$SH" "$SCRIPT" --headless --dry-run --version 0.60.14
    expect "the server has no package-manager method" 1 "no package-manager method" "$SH" "$SCRIPT" --headless --method package-manager --dry-run
    expect "--setup is for --headless" 1 "--setup is for --headless" "$SH" "$SCRIPT" --setup --dry-run
    AGENTMUX_INSTALL_OS=FreeBSD expect "the server has no build for an unknown system" 1 "unsupported system" "$SH" "$SCRIPT" --headless --dry-run --version 0.60.14

    # ASCII only, no smart quotes
    if LC_ALL=C grep -nP '[^\x00-\x7F]' "$SCRIPT" > /dev/null; then fail "install.sh is ASCII only"; else pass "install.sh is ASCII only"; fi
    unset AGENTMUX_INSTALL_OS AGENTMUX_INSTALL_ARCH
done

# ---- the pinned keys are the app's keys ----
if command -v node > /dev/null 2>&1; then
    want="$(node -e 'const k=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).keys;console.log(k.map(x=>x.id+":"+x.public_key).join(" "))' "$REPO_ROOT/crates/common/update-keys.json")"
    have="$(sed -n 's/^UPDATE_KEYS="\(.*\)"$/\1/p' "$SCRIPT")"
    if [ "$want" = "$have" ]; then pass "UPDATE_KEYS equals crates/common/update-keys.json"; else fail "UPDATE_KEYS ('$have') differs from crates/common/update-keys.json ('$want')"; fi
else
    echo "skip - node not found, key sync not checked"
fi
if command -v node > /dev/null 2>&1; then
    want="$(sed -n 's/^export const SSHSIG_FLOOR = "\(.*\)";$/\1/p' "$REPO_ROOT/scripts/release-manifest.mjs")"
    have="$(sed -n 's/^SSHSIG_FLOOR="\(.*\)"$/\1/p' "$SCRIPT")"
    if [ -n "$want" ] && [ "$want" = "$have" ]; then pass "SSHSIG_FLOOR equals scripts/release-manifest.mjs's"; else fail "SSHSIG_FLOOR ('$have') differs from scripts/release-manifest.mjs ('$want')"; fi
fi

# ---- the download checks, against a release made here ----
if ! openssl pkeyutl -help 2>&1 | grep -q -- '-rawin'; then
    echo "skip - this openssl cannot check Ed25519 signatures; download checks not run"
else
    echo "== download checks =="
    VER=9.9.9
    NAME="AgentMux_${VER}_amd64-portable.tar.xz"
    openssl genpkey -algorithm ed25519 -out "$W/priv.pem" 2> /dev/null
    openssl pkey -in "$W/priv.pem" -pubout -outform DER 2> /dev/null | tail -c 32 | openssl base64 -A > "$W/pub.b64"
    TESTKEYS="t1:$(cat "$W/pub.b64")"

    # make_release <dir> <tag> [name to list in the manifest] : a tar.xz with an AgentMux/agentmux.sh, its manifest, the envelope and the signature
    make_release() {
        d="$1"; tag="$2"; listed="${3:-$NAME}"
        mkdir -p "$d" "$W/pkg/AgentMux"
        printf '#!/bin/sh\necho hello\n' > "$W/pkg/AgentMux/agentmux.sh"; chmod +x "$W/pkg/AgentMux/agentmux.sh"
        tar -cJf "$d/$NAME" -C "$W/pkg" AgentMux
        sign_release "$d" "$tag" "$listed" "$NAME"
    }
    # sign_release <dir> <tag> <name to list in the manifest> <the file in the dir it describes>
    sign_release() {
        d="$1"; tag="$2"; listed="$3"; file="$4"
        size="$(wc -c < "$d/$file" | tr -d ' ')"
        sha="$(sha256_hex < "$d/$file")"
        # The same shape release-manifest.mjs writes: indented JSON, each file as name, size, sha256.
        # With UPGRADE_JSON set, the manifest also carries an `upgrade` object, as a release made since the signed floor does.
        up=""; [ -z "${UPGRADE_JSON:-}" ] || up="$(printf ',\n  "upgrade": %s' "$UPGRADE_JSON")"
        printf '{\n  "format": 1,\n  "version": "%s",\n  "tag": "%s",\n  "files": [\n    {\n      "name": "%s",\n      "size": %s,\n      "sha256": "%s"\n    }\n  ]%s\n}\n' "$VER" "$tag" "$listed" "$size" "$sha" "$up" > "$d/AgentMux-$VER-manifest.json"
        msha="$(sha256_hex < "$d/AgentMux-$VER-manifest.json")"
        printf '{\n  "format": 1,\n  "tag": "%s",\n  "manifest_sha256": "%s",\n  "created_at": "2026-11-04T00:00:00Z"\n}\n' "$tag" "$msha" > "$d/AgentMux-$VER-envelope.json"
        printf 't1 %s\n' "$(openssl pkeyutl -sign -inkey "$W/priv.pem" -rawin -in "$d/AgentMux-$VER-envelope.json" | openssl base64 -A)" > "$d/AgentMux-$VER-envelope.json.sig"
    }
    run_install() { # <release dir> [extra args...]
        rel="$1"; shift
        if [ -z "${KEEP_HOME:-}" ]; then rm -rf "$W/h"; fi
        mkdir -p "$W/h"
        HOME="$W/h" AGENTMUX_INSTALL_ROOT="$W/none" AGENTMUX_INSTALL_OS=Linux AGENTMUX_INSTALL_ARCH=x86_64 AGENTMUX_INSTALL_PM=none \
            AGENTMUX_INSTALL_TEST_KEYS="${KEYS:-$TESTKEYS}" AGENTMUX_INSTALL_RELEASE_BASE="$rel" sh "$SCRIPT" --no-launch --method download --version "$VER" "$@"
    }

    make_release "$W/good" "v$VER"
    expect "a good release installs" 0 "matches the signed manifest" run_install "$W/good"
    [ -x "$W/h/.local/share/agentmux/AgentMux/agentmux.sh" ] && [ -L "$W/h/.local/bin/agentmux" ] && pass "the portable copy and the agentmux link exist" || fail "the portable copy and the agentmux link exist"

    # A manifest with an `upgrade` object (the floor, the rollout flag, a field this script has never heard of) is read the same way.
    UPGRADE_JSON='{"floor": "0.55.0", "shared_store_changed": true, "future": {"a": 1}}'; make_release "$W/withupgrade" "v$VER"; UPGRADE_JSON=""
    grep -q '"upgrade"' "$W/withupgrade/AgentMux-$VER-manifest.json" && pass "the test release's manifest carries an upgrade object" || fail "the test release's manifest carries an upgrade object"
    expect "a release whose manifest carries an upgrade object installs the same" 0 "matches the signed manifest" run_install "$W/withupgrade"

    cp -r "$W/good" "$W/badsize"; printf 'x' >> "$W/badsize/$NAME"
    expect "a changed file is refused" 1 "bytes, the manifest says" run_install "$W/badsize"

    cp -r "$W/good" "$W/badhash"; size="$(wc -c < "$W/good/$NAME")"; head -c "$size" /dev/urandom > "$W/badhash/$NAME"
    expect "a same-size different file is refused" 1 "does not match the manifest's SHA-256" run_install "$W/badhash"

    cp -r "$W/good" "$W/badsig"; first="$(cut -c4 "$W/badsig/AgentMux-$VER-envelope.json.sig" | head -n 1)"; swap=A; [ "$first" = A ] && swap=B
    sed_inplace "s/^t1 ./t1 $swap/" "$W/badsig/AgentMux-$VER-envelope.json.sig"
    expect "a wrong signature is refused" 1 "signature does not match" run_install "$W/badsig"

    cp -r "$W/good" "$W/badmanifest"; sed_inplace 's/"format": 1/"format":  1/' "$W/badmanifest/AgentMux-$VER-manifest.json"
    expect "a changed manifest is refused" 1 "not the one the envelope names" run_install "$W/badmanifest"

    run_install "$W/good" > /dev/null 2>&1
    mkdir -p "$W/pkg/AgentMux/usr/bin"
    printf '#!/bin/sh\necho "version GLIBC_2.35 not found" >&2\nexit 1\n' > "$W/pkg/AgentMux/usr/bin/agentmux-srv-$VER-linux.x64"
    chmod +x "$W/pkg/AgentMux/usr/bin/agentmux-srv-$VER-linux.x64"
    make_release "$W/oldglibc" "v$VER"; rm -rf "$W/pkg/AgentMux/usr"
    KEEP_HOME=1 expect "a portable copy this system cannot start is refused" 1 "cannot start on this system" run_install "$W/oldglibc"
    if [ -x "$W/h/.local/share/agentmux/AgentMux/agentmux.sh" ] && [ ! -e "$W/h/.local/share/agentmux/AgentMux/usr" ] && [ ! -e "$W/h/.local/share/agentmux/.unpack" ]; then pass "the portable copy that worked is left as it was"; else fail "the portable copy that worked is left as it was"; fi

    make_release "$W/othertag" "v1.2.3"
    expect "an envelope for another release is refused" 1 "another release" run_install "$W/othertag"

    make_release "$W/unlisted" "v$VER" "Other.tar.xz"
    expect "a file the signed manifest does not list is refused" 1 "does not list $NAME" run_install "$W/unlisted"

    # ---- the server package, from a release made here ----
    SNAME="agentmux-headless-${VER}-linux-x64.tar.gz"
    # make_server_release <dir> <tag> [what to leave out of the package: srv|web]
    make_server_release() {
        d="$1"; tag="$2"; leave="${3:-}"
        top="agentmux-headless-${VER}-linux-x64"
        rm -rf "$W/spkg"; mkdir -p "$d" "$W/spkg/$top/bin" "$W/spkg/$top/web"
        printf '#!/bin/sh\necho "the server program: $0 $*"\n' > "$W/spkg/$top/bin/agentmux"
        cp "$W/spkg/$top/bin/agentmux" "$W/spkg/$top/bin/agentmux-srv"
        chmod +x "$W/spkg/$top/bin/agentmux" "$W/spkg/$top/bin/agentmux-srv"
        printf '<html></html>\n' > "$W/spkg/$top/web/index.html"
        if [ "$leave" = srv ]; then rm "$W/spkg/$top/bin/agentmux-srv"; fi
        if [ "$leave" = web ]; then rm "$W/spkg/$top/web/index.html"; fi
        if [ "$leave" = oldglibc ]; then cp "$W/toonew" "$W/spkg/$top/bin/agentmux-srv"; fi
        tar -czf "$d/$SNAME" -C "$W/spkg" "$top"
        sign_release "$d" "$tag" "$SNAME" "$SNAME"
    }
    run_server_install() { # <release dir> [extra args...]; the home is $W/hs, left in place for the checks
        rel="$1"; shift
        if [ -z "${KEEP_HS:-}" ]; then rm -rf "$W/hs"; fi
        mkdir -p "$W/hs"
        HOME="$W/hs" PATH="${SERVER_TEST_PATH:-$PATH}" AGENTMUX_INSTALL_ROOT="$W/none" AGENTMUX_INSTALL_OS=Linux AGENTMUX_INSTALL_ARCH=x86_64 \
            AGENTMUX_INSTALL_TEST_KEYS="$TESTKEYS" AGENTMUX_INSTALL_RELEASE_BASE="$rel" sh "$SCRIPT" --headless --version "$VER" "$@"
    }

    # A program built for a newer system than this one: the loader refuses it before it runs.
    printf '#!/bin/sh\necho "$0: /lib/libc.so.6: version GLIBC_2.35 not found" >&2\nexit 1\n' > "$W/toonew"; chmod +x "$W/toonew"
    make_server_release "$W/sgood" "v$VER"
    expect "a good server release installs" 0 "matches the signed manifest" run_server_install "$W/sgood"
    if [ -x "$W/hs/.agentmux/headless/$VER/bin/agentmux" ] && [ -f "$W/hs/.agentmux/headless/$VER/web/index.html" ]; then pass "the server package is unpacked under its version"; else fail "the server package is unpacked under its version"; fi
    if [ "$(readlink "$W/hs/.agentmux/headless/current")" = "$W/hs/.agentmux/headless/$VER" ]; then pass "current points at the new version"; else fail "current points at the new version"; fi
    if [ -L "$W/hs/.local/bin/agentmux-headless" ] && [ -L "$W/hs/.local/bin/agentmux" ]; then pass "both names are linked when agentmux is free"; else fail "both names are linked when agentmux is free"; fi
    expect "the linked program runs from the install" 0 "the server program" "$W/hs/.local/bin/agentmux-headless" status
    KEEP_HS=1 expect "a second install over the first works" 0 "matches the signed manifest" run_server_install "$W/sgood"
    if [ -L "$W/hs/.local/bin/agentmux-headless" ] && [ -L "$W/hs/.local/bin/agentmux" ]; then pass "a reinstall keeps both links"; else fail "a reinstall keeps both links"; fi
    KEEP_HS=1 expect "a reinstall does not call its own agentmux link another program" 0 "next: run  agentmux setup" run_server_install "$W/sgood"

    # An install from before the rename (~/.agentmux/server, linked as agentmux-server and agentmux) is taken over:
    # the links move to the new program, and the old folder is named so it can be removed, not deleted.
    rm -rf "$W/hs"; mkdir -p "$W/hs/.agentmux/server/0.60.1/bin" "$W/hs/.local/bin"
    printf '#!/bin/sh\necho old\n' > "$W/hs/.agentmux/server/0.60.1/bin/agentmux"; chmod +x "$W/hs/.agentmux/server/0.60.1/bin/agentmux"
    ln -s "$W/hs/.agentmux/server/0.60.1" "$W/hs/.agentmux/server/current"
    ln -s "$W/hs/.agentmux/server/current/bin/agentmux" "$W/hs/.local/bin/agentmux-server"
    ln -s "$W/hs/.agentmux/server/current/bin/agentmux" "$W/hs/.local/bin/agentmux"
    KEEP_HS=1 expect "an install from before the rename is named, with how to remove it" 0 "from before the rename" run_server_install "$W/sgood"
    if [ "$(readlink "$W/hs/.local/bin/agentmux")" = "$W/hs/.agentmux/headless/current/bin/agentmux" ]; then pass "its agentmux link now leads to the new install"; else fail "its agentmux link now leads to the new install"; fi
    if [ ! -e "$W/hs/.local/bin/agentmux-server" ] && [ ! -L "$W/hs/.local/bin/agentmux-server" ]; then pass "the old agentmux-server link is gone"; else fail "the old agentmux-server link is gone"; fi
    if [ -f "$W/hs/.agentmux/server/0.60.1/bin/agentmux" ]; then pass "the old folder is left for the person to remove"; else fail "the old folder is left for the person to remove"; fi

    # A launcher already at ~/.local/bin/agentmux (the desktop's) is left alone even when that folder is not on the PATH.
    rm -rf "$W/hs"; mkdir -p "$W/hs/.local/bin"; printf '#!/bin/sh\necho desktop-launcher\n' > "$W/hs/.local/bin/agentmux"; chmod +x "$W/hs/.local/bin/agentmux"
    KEEP_HS=1 expect "a launcher at the link's path is named in the note" 0 "run this one as  agentmux-headless" run_server_install "$W/sgood"
    expect "the launcher at the link's path is untouched" 0 "desktop-launcher" "$W/hs/.local/bin/agentmux"
    if [ -L "$W/hs/.local/bin/agentmux-headless" ]; then pass "agentmux-headless is linked beside it"; else fail "agentmux-headless is linked beside it"; fi
    unset KEEP_HS

    # Something else named agentmux (the desktop app's launcher) is left alone.
    mkdir -p "$W/fakebin"; printf '#!/bin/sh\necho desktop\n' > "$W/fakebin/agentmux"; chmod +x "$W/fakebin/agentmux"
    SERVER_TEST_PATH="$W/fakebin:$PATH" expect "another agentmux on the PATH is named in the note" 0 "run this one as  agentmux-headless" run_server_install "$W/sgood"
    if [ -L "$W/hs/.local/bin/agentmux-headless" ] && [ ! -e "$W/hs/.local/bin/agentmux" ]; then pass "only agentmux-headless is linked then"; else fail "only agentmux-headless is linked then"; fi
    expect "the other agentmux is untouched" 0 "desktop" "$W/fakebin/agentmux"

    SERVER_TEST_PATH="$W/fakebin:$PATH" expect "--setup runs setup under the name that is free" 0 "the server program" run_server_install "$W/sgood" --setup
    cp -r "$W/sgood" "$W/sbad2"; printf 'x' >> "$W/sbad2/$SNAME"
    expect "a changed server package is refused" 1 "bytes, the manifest says" run_server_install "$W/sbad2"
    if [ ! -e "$W/hs/.agentmux/headless/$VER" ]; then pass "nothing is installed from a refused package"; else fail "nothing is installed from a refused package"; fi
    make_server_release "$W/snosrv" "v$VER" srv
    expect "a package with no server program is refused" 1 "is not an AgentMux Headless package" run_server_install "$W/snosrv"
    make_server_release "$W/snoweb" "v$VER" web
    expect "a package with no web UI is refused" 1 "is not an AgentMux Headless package" run_server_install "$W/snoweb"
    run_server_install "$W/sgood" > /dev/null 2>&1
    make_server_release "$W/sold" "v$VER" oldglibc
    KEEP_HS=1 expect "a server this system cannot start is refused" 1 "cannot start on this system" run_server_install "$W/sold"
    expect "the install that worked is still the current one" 0 "the server program" "$W/hs/.agentmux/headless/current/bin/agentmux-srv"
    if [ ! -e "$W/hs/.agentmux/headless/$VER.new" ]; then pass "the refused unpack is removed"; else fail "the refused unpack is removed"; fi
    make_server_release "$W/sunlisted" "v$VER"; sign_release "$W/sunlisted" "v$VER" "Other.tar.gz" "$SNAME"
    expect "a server package the signed manifest does not list is refused" 1 "does not list $SNAME" run_server_install "$W/sunlisted"
    expect "a release with no package for this system says so" 1 "has no AgentMux Headless package for this system" run_server_install "$W/sunlisted"

    # ---- a system whose openssl cannot check Ed25519 (a stock Mac's LibreSSL 3.3.6): which check ran, and what --require-signature does ----
    mkdir -p "$W/libre"
    printf '#!/bin/sh\ncase "$1" in\n    version) echo "LibreSSL 3.3.6" ;;\n    pkeyutl) echo "usage: pkeyutl [-in file] [-inkey file] [-sign] [-verify]" >&2; exit 1 ;;\n    base64) exec "%s" "$@" ;;\n    *) exit 1 ;;\nesac\n' "$(command -v openssl)" > "$W/libre/openssl"
    chmod +x "$W/libre/openssl"
    # A system whose ssh-keygen has no -Y (OpenSSH before 8.0) as well: the hash-only case, the one these checks are about.
    mkdir -p "$W/oldssh"; printf '#!/bin/sh\necho "ssh-keygen: illegal option -- Y" >&2\nexit 1\n' > "$W/oldssh/ssh-keygen"; chmod +x "$W/oldssh/ssh-keygen"
    run_libre() { PATH="$W/oldssh:$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="${PLACES:-$W/nowhere}" run_install "$@"; }
    expect "LibreSSL: installs on the hashes and says the signature was NOT checked" 0 "signature NOT checked" run_libre "$W/good"
    expect "LibreSSL: names the openssl that cannot" 0 "LibreSSL 3.3.6" run_libre "$W/good"
    expect "LibreSSL: says what was checked instead" 0 "size and SHA-256" run_libre "$W/good"
    expect "LibreSSL: the final line does not claim a signed manifest" 0 "the manifest's signature was not checked" run_libre "$W/good"
    refuses_to_contain "LibreSSL: never says the signature was checked" "signature of the release checked" run_libre "$W/good"
    expect "LibreSSL: --require-signature refuses" 1 "cannot be checked here (LibreSSL 3.3.6" run_libre "$W/good" --require-signature
    expect "LibreSSL: a changed file is still refused" 1 "does not match the manifest's SHA-256" run_libre "$W/badhash"
    PLACES="$(command -v openssl)" expect "LibreSSL first on the PATH, an OpenSSL 3 in the usual places: the signature is checked" 0 "signature of the release checked: Ed25519, with OpenSSL 3" run_libre "$W/good"
    PLACES="$(command -v openssl)" expect "that check is also what --require-signature wants" 0 "signature of the release checked" run_libre "$W/good" --require-signature
    PLACES="$(command -v openssl)" expect "and a wrong signature is refused there" 1 "signature does not match" run_libre "$W/badsig"
    expect "the real openssl: the message names Ed25519 and the version" 0 "signature of the release checked: Ed25519, with OpenSSL 3" run_install "$W/good"

    # ---- "latest" is never below the floor the script ships with, unless its Ed25519 signature is checked ----
    mkdir -p "$W/latest"
    printf '#!/bin/sh\nprintf "https://github.com/agentmuxai/agentmux/releases/tag/v%%s" "$FAKE_LATEST"\n' > "$W/latest/curl"; chmod +x "$W/latest/curl"
    run_latest() { # <release dir> [args...]: no --version, so the version is what the (fake) network says is the latest: $VER
        rel="$1"; shift
        rm -rf "$W/h" && mkdir -p "$W/h"
        FAKE_LATEST="$VER" HOME="$W/h" PATH="$W/latest:${LPATH:-$PATH}" AGENTMUX_INSTALL_ROOT="$W/none" AGENTMUX_INSTALL_OS=Linux AGENTMUX_INSTALL_ARCH=x86_64 AGENTMUX_INSTALL_PM=none \
            AGENTMUX_INSTALL_TEST_KEYS="${KEYS:-$TESTKEYS}" AGENTMUX_INSTALL_RELEASE_BASE="$rel" sh "$SCRIPT" --no-launch --method download "$@"
    }
    AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 expect "stale latest: a latest below the floor is installed when its Ed25519 signature is checked" 0 "signature of the release checked: Ed25519, with OpenSSL 3" run_latest "$W/good"
    AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 LPATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" expect "stale latest: a latest below the floor that can only be checked by its hashes is refused" 1 "is older than 99.0.0, which this script ships with" run_latest "$W/good"
    AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 LPATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" expect "stale latest: the refusal says how to install an older release on purpose" 1 "Give the version with --version" run_latest "$W/good"
    AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 LPATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" refuses_to_contain "stale latest: the refusal comes before anything is downloaded" "+ download" run_latest "$W/good"
    AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 LPATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" refuses_to_contain "stale latest: nothing is installed on hashes alone" "matches the manifest" run_latest "$W/good"
    AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 LPATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" expect "stale latest: --require-signature refuses too" 1 "not installing" run_latest "$W/good" --require-signature
    AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 LPATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" expect "an explicit older version still installs as before, with the honest text" 0 "signature NOT checked" run_latest "$W/good" --version "$VER"
    AGENTMUX_INSTALL_SSHSIG_FLOOR="$VER" LPATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" refuses_to_contain "a latest at the floor is not stale" "which this script ships with" run_latest "$W/good"

    # ---- the SSH signature of the same envelope, checked with the system's ssh-keygen (what a stock Mac can do) ----
    if [ -n "${CI:-}" ] && ! command -v ssh-keygen > /dev/null 2>&1; then fail "ssh-keygen is installed where CI runs (a skip here would hide these checks)"; fi
    if ! command -v ssh-keygen > /dev/null 2>&1; then
        echo "skip - no ssh-keygen: the SSH signature checks are not run"
    else
        ssh-keygen -q -t ed25519 -N '' -f "$W/sshA" -C a && ssh-keygen -q -t ed25519 -N '' -f "$W/sshB" -C b
        rawkey() { awk '{print $2}' "$1.pub" | openssl base64 -d -A | tail -c 32 | openssl base64 -A; }
        KEYA="t2:$(rawkey "$W/sshA")"
        # sign_ssh <release dir> <key> [namespace]: the envelope's SSH signature as AgentMux-<v>-envelope.json.sshsig
        sign_ssh() {
            cp "$1/AgentMux-$VER-envelope.json" "$W/ev.json"
            rm -f "$W/ev.json.sig"
            ssh-keygen -q -Y sign -f "$2" -n "${3:-agentmux-release}" "$W/ev.json" && mv "$W/ev.json.sig" "$1/AgentMux-$VER-envelope.json.sshsig"
        }
        run_ssh() { KEYS="$KEYA" PATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" run_install "$@"; }

        rm -rf "$W/ssh-good" && cp -r "$W/good" "$W/ssh-good" && sign_ssh "$W/ssh-good" "$W/sshA"
        expect "SSH signature: a stock-Mac-like system (LibreSSL) checks the release with ssh-keygen" 0 "signature of the release checked: Ed25519 (SSH signature), with " run_ssh "$W/ssh-good"
        expect "SSH signature: the install goes on to match the manifest" 0 "matches the signed manifest" run_ssh "$W/ssh-good"
        refuses_to_contain "SSH signature: nothing says the signature was not checked" "NOT checked" run_ssh "$W/ssh-good"
        expect "SSH signature: --require-signature passes with it" 0 "signature of the release checked" run_ssh "$W/ssh-good" --require-signature

        cp -r "$W/ssh-good" "$W/ssh-changed" && printf ' ' >> "$W/ssh-changed/AgentMux-$VER-envelope.json"
        expect "SSH signature: a changed envelope is refused" 1 "signature does not match" run_ssh "$W/ssh-changed"

        rm -rf "$W/ssh-ns" && cp -r "$W/good" "$W/ssh-ns" && sign_ssh "$W/ssh-ns" "$W/sshA" "another-namespace"
        expect "SSH signature: another namespace is refused" 1 "signature does not match" run_ssh "$W/ssh-ns"

        rm -rf "$W/ssh-other" && cp -r "$W/good" "$W/ssh-other" && sign_ssh "$W/ssh-other" "$W/sshB"
        expect "SSH signature: a good signature by a key that is not pinned is refused (the key inside it is never trusted)" 1 "signature does not match" run_ssh "$W/ssh-other"
        expect "SSH signature: it is accepted when that key is the pinned one" 0 "signature of the release checked" env KEYS="t2:$(rawkey "$W/sshB")" PATH="$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" AGENTMUX_INSTALL_TEST_KEYS="t2:$(rawkey "$W/sshB")" HOME="$W/h3" AGENTMUX_INSTALL_ROOT="$W/none" AGENTMUX_INSTALL_OS=Linux AGENTMUX_INSTALL_ARCH=x86_64 AGENTMUX_INSTALL_PM=none AGENTMUX_INSTALL_RELEASE_BASE="$W/ssh-other" sh "$SCRIPT" --no-launch --method download --version "$VER"

        # No quiet downgrade: from the floor on, a release without the SSH signature is refused where only that check is possible.
        expect "SSH signature: from the floor on, a release without one is refused, not installed on hashes" 1 "should carry AgentMux-$VER-envelope.json.sshsig" run_ssh "$W/good"
        refuses_to_contain "SSH signature: the refusal is not a hash-only install" "matches the manifest" run_ssh "$W/good"
        # A suffix on the version is ignored: 9.9.9-rc1 is at the floor 9.9.9 (never below it), and below 9.9.10.
        OLDVER="$VER"; OLDNAME="$NAME"; VER="9.9.9-rc1"; NAME="AgentMux_${VER}_amd64-portable.tar.xz"
        make_release "$W/rc" "v$VER"
        AGENTMUX_INSTALL_SSHSIG_FLOOR=9.9.9 expect "SSH signature: a version with a suffix is at the floor, not below it" 1 "should carry AgentMux-$VER-envelope.json.sshsig" run_ssh "$W/rc"
        AGENTMUX_INSTALL_SSHSIG_FLOOR=9.9.10 expect "SSH signature: and below the next floor it is hashes only" 0 "signature NOT checked" run_ssh "$W/rc"
        VER="$OLDVER"; NAME="$OLDNAME"
        # Below the floor (a release from before the first one that carries it): today's behaviour, said plainly.
        AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 expect "SSH signature: below the floor, hashes only, and it says so" 0 "signature NOT checked" run_ssh "$W/good"
        AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 expect "SSH signature: below the floor, it says the release is older than the first with an SSH signature, not that ssh-keygen is missing" 0 "is older than 99.0.0, the first with an SSH signature" run_ssh "$W/good"
        AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 refuses_to_contain "SSH signature: below the floor it does not blame ssh-keygen" "no ssh-keygen of OpenSSH 8.0 or newer" run_ssh "$W/good"
        AGENTMUX_INSTALL_SSHSIG_FLOOR=99.0.0 expect "SSH signature: below the floor, --require-signature refuses" 1 "cannot be checked here" run_ssh "$W/good" --require-signature
        # An ssh-keygen with no -Y (OpenSSH before 8.0) cannot check: hashes only, and --require-signature refuses.
        run_oldssh() { KEYS="$KEYA" PATH="$W/oldssh:$W/libre:$PATH" AGENTMUX_INSTALL_OPENSSL_PLACES="$W/nowhere" run_install "$@"; }
        expect "SSH signature: an old OpenSSH (no -Y) falls back to hashes and says so" 0 "signature NOT checked" run_oldssh "$W/good"
        expect "SSH signature: an old OpenSSH is named as the reason" 0 "no ssh-keygen of OpenSSH 8.0 or newer" run_oldssh "$W/good"
        expect "SSH signature: an old OpenSSH is not blamed for a missing .sshsig" 0 "matches the manifest" run_oldssh "$W/good"
        expect "SSH signature: an old OpenSSH with --require-signature is refused" 1 "OpenSSH 8.0 or newer" run_oldssh "$W/good" --require-signature
        # With OpenSSL 3 the existing check is used first and needs no .sshsig.
        expect "SSH signature: with OpenSSL 3 the .sig is checked and no .sshsig is needed" 0 "signature of the release checked: Ed25519, with OpenSSL 3" run_install "$W/good"
    fi

    # ---- curl with no CA certificates ----
    for code in 60 77 6; do mkdir -p "$W/curl$code"; printf '#!/bin/sh\nexit %s\n' "$code" > "$W/curl$code/curl"; chmod +x "$W/curl$code/curl"; done
    run_nonet() { # <dir with a fake curl first on the PATH> [args...]
        d="$1"; shift
        HOME="$W/h2" PATH="$d:$PATH" AGENTMUX_INSTALL_ROOT="$W/none" AGENTMUX_INSTALL_OS=Linux AGENTMUX_INSTALL_ARCH=x86_64 AGENTMUX_INSTALL_PM=none \
            sh "$SCRIPT" --no-launch --method download "$@"
    }
    expect "curl error 77 looking up the release: install ca-certificates" 1 "ca-certificates package is not installed" run_nonet "$W/curl77"
    expect "curl error 77 names the lookup that failed" 1 "could not look up the latest release" run_nonet "$W/curl77"
    expect "curl error 60 looking up the release: install ca-certificates" 1 "sudo apt-get install ca-certificates" run_nonet "$W/curl60"
    expect "curl error 77 while downloading: install ca-certificates" 1 "ca-certificates package is not installed" run_nonet "$W/curl77" --version "$VER"
    expect "curl error 60 while downloading names the file" 1 "could not download https://github.com/agentmuxai/agentmux/releases/download/v$VER/AgentMux-$VER-manifest.json" run_nonet "$W/curl60" --version "$VER"
    refuses_to_contain "another curl failure (6, no such host) is not blamed on certificates" "ca-certificates" run_nonet "$W/curl6"
    expect "another curl failure keeps its plain message" 1 "could not look up the latest release" run_nonet "$W/curl6"

    # ---- after an install into ~/.local/bin: where it is, how to run it now, how to put it on the PATH ----
    expect "the portable install gives the full path to run now" 0 "run it now with the full path:  $W/h/.local/bin/agentmux" run_install "$W/good"
    expect "the portable install gives the line that adds it to this shell's PATH" 0 'export PATH="$HOME/.local/bin:$PATH"' run_install "$W/good"
    PATH="$W/h/.local/bin:$PATH" refuses_to_contain "no PATH hint when the folder is already on the PATH" "export PATH" run_install "$W/good"
    expect "the server install gives the full path to run now" 0 "run it now with the full path:  $W/hs/.local/bin/agentmux" run_server_install "$W/sgood"
    expect "the server install gives the PATH line too" 0 'export PATH="$HOME/.local/bin:$PATH"' run_server_install "$W/sgood"

    # ---- the PATH line is put in the file the person's own shell reads (macOS's zsh never reads ~/.profile) ----
    marked() { grep -c ">>> agentmux PATH >>>" "$1" 2> /dev/null; }
    SHELL=/bin/zsh expect "zsh: the files are named" 0 "added ~/.local/bin to your PATH in $W/h/.zprofile and $W/h/.zshrc" run_install "$W/good"
    [ "$(marked "$W/h/.zprofile")" = 1 ] && [ "$(marked "$W/h/.zshrc")" = 1 ] && pass "zsh: ~/.zprofile and ~/.zshrc each get the block" || fail "zsh: ~/.zprofile and ~/.zshrc each get the block"
    [ ! -e "$W/h/.profile" ] && pass "zsh: ~/.profile is left alone" || fail "zsh: ~/.profile is left alone"
    grep -qF 'export PATH="$HOME/.local/bin:$PATH"' "$W/h/.zprofile" && pass "the block puts ~/.local/bin on the PATH" || fail "the block puts ~/.local/bin on the PATH"
    SHELL=/bin/zsh KEEP_HOME=1 expect "a second run says the lines are there already" 0 "already has the lines" run_install "$W/good" --force
    [ "$(marked "$W/h/.zprofile")" = 1 ] && pass "a second run does not add the block again" || fail "a second run does not add the block again"
    ( HOME="$W/h"; PATH="/usr/bin:/bin"; . "$W/h/.zprofile"; case ":$PATH:" in *":$W/h/.local/bin:"*) exit 0 ;; *) exit 1 ;; esac ) && pass "sourcing the file puts ~/.local/bin on the PATH" || fail "sourcing the file puts ~/.local/bin on the PATH"
    SHELL=/bin/bash expect "bash on Linux: ~/.profile when there is no ~/.bash_profile" 0 "added ~/.local/bin to your PATH in $W/h/.profile" run_install "$W/good"
    mkdir -p "$W/h" && : > "$W/h/.bash_profile" && : > "$W/h/.bashrc"
    SHELL=/bin/bash KEEP_HOME=1 expect "bash: an existing ~/.bash_profile and ~/.bashrc are the ones used" 0 "in $W/h/.bash_profile and $W/h/.bashrc" run_install "$W/good"
    SHELL=/usr/bin/fish expect "fish: a file of its own in conf.d" 0 "in $W/h/.config/fish/conf.d/agentmux.fish" run_install "$W/good"
    grep -qF 'set -gx PATH "$HOME/.local/bin" $PATH' "$W/h/.config/fish/conf.d/agentmux.fish" && pass "fish: the block is fish syntax" || fail "fish: the block is fish syntax"
    SHELL= expect "no known shell: ~/.profile" 0 "added ~/.local/bin to your PATH in $W/h/.profile" run_install "$W/good"
    SHELL=/bin/zsh expect "--no-modify-path says how to do it by hand" 0 "to add it to the PATH of this shell" run_install "$W/good" --no-modify-path
    [ ! -e "$W/h/.zprofile" ] && [ ! -e "$W/h/.zshrc" ] && pass "--no-modify-path writes no startup file" || fail "--no-modify-path writes no startup file"
    SHELL=/bin/zsh PATH="$W/h/.local/bin:$PATH" run_install "$W/good" > /dev/null 2>&1
    [ ! -e "$W/h/.zprofile" ] && pass "nothing is written when ~/.local/bin is on the PATH already" || fail "nothing is written when ~/.local/bin is on the PATH already"
    # The file choice per system, from the script's own functions.
    path_files_for() { # <OS: linux|macos> <shell path> <home> [ZDOTDIR] [XDG_CONFIG_HOME]
        ( OS="$1"; SHELL="$2"; HOME="$3"; ZDOTDIR="${4:-}"; XDG_CONFIG_HOME="${5:-}"; eval "$(sed -n '/^# ---- the PATH ----/,/^# ---- Linux ----/p' "$SCRIPT")"; path_files | tr '
' ' ' )
    }
    mkdir -p "$W/hm"
    [ "$(path_files_for macos "" "$W/hm")" = "$W/hm/.zprofile $W/hm/.zshrc " ] && pass "macOS with no \$SHELL set: zsh's files" || fail "macOS with no \$SHELL set: zsh's files ($(path_files_for macos "" "$W/hm"))"
    [ "$(path_files_for macos /bin/bash "$W/hm")" = "$W/hm/.bash_profile " ] && pass "bash on macOS: ~/.bash_profile, never ~/.profile" || fail "bash on macOS: ~/.bash_profile, never ~/.profile"
    mkdir -p "$W/hp" "$W/hl" && : > "$W/hp/.profile" && : > "$W/hl/.bash_login"
    [ "$(path_files_for macos /bin/bash "$W/hp")" = "$W/hp/.profile " ] && pass "bash on macOS with only ~/.profile: that file, so a new ~/.bash_profile does not shadow it" || fail "bash on macOS with only ~/.profile ($(path_files_for macos /bin/bash "$W/hp"))"
    [ "$(path_files_for linux /bin/bash "$W/hl")" = "$W/hl/.bash_login " ] && pass "bash with only ~/.bash_login: that file" || fail "bash with only ~/.bash_login ($(path_files_for linux /bin/bash "$W/hl"))"
    [ "$(path_files_for linux "" "$W/hm")" = "$W/hm/.profile " ] && pass "Linux with no \$SHELL set: ~/.profile" || fail "Linux with no \$SHELL set: ~/.profile"
    # zsh reads its files from ZDOTDIR when it is set, and from the home folder only when it is not; fish reads conf.d from XDG_CONFIG_HOME.
    [ "$(path_files_for linux /bin/zsh "$W/hm")" = "$W/hm/.zprofile $W/hm/.zshrc " ] && pass "zsh with no ZDOTDIR: the home folder's files" || fail "zsh with no ZDOTDIR ($(path_files_for linux /bin/zsh "$W/hm"))"
    [ "$(path_files_for linux /bin/zsh "$W/hm" "$W/zd")" = "$W/zd/.zprofile $W/zd/.zshrc " ] && pass "zsh with ZDOTDIR set: its files, not the home folder's" || fail "zsh with ZDOTDIR set ($(path_files_for linux /bin/zsh "$W/hm" "$W/zd"))"
    [ "$(path_files_for linux /usr/bin/fish "$W/hm")" = "$W/hm/.config/fish/conf.d/agentmux.fish " ] && pass "fish with no XDG_CONFIG_HOME: ~/.config" || fail "fish with no XDG_CONFIG_HOME ($(path_files_for linux /usr/bin/fish "$W/hm"))"
    [ "$(path_files_for linux /usr/bin/fish "$W/hm" "" "$W/xdg")" = "$W/xdg/fish/conf.d/agentmux.fish " ] && pass "fish with XDG_CONFIG_HOME set: that folder" || fail "fish with XDG_CONFIG_HOME set ($(path_files_for linux /usr/bin/fish "$W/hm" "" "$W/xdg"))"

    # With the app's real key the test signature must not verify.
    expect "another key's signature is refused" 1 "signature does not match" env AGENTMUX_INSTALL_TEST_KEYS="k1:m9HRZ4UOiBU2vyrjlHXj1D0CjfhAazI2DGdII9JSJLE=" HOME="$W/h" AGENTMUX_INSTALL_ROOT="$W/none" AGENTMUX_INSTALL_OS=Linux AGENTMUX_INSTALL_ARCH=x86_64 AGENTMUX_INSTALL_PM=none AGENTMUX_INSTALL_RELEASE_BASE="$W/good" sh "$SCRIPT" --no-launch --method download --version "$VER"
fi

# The launcher at the top of the Linux tarball, run the way the installer leaves it: through ~/.local/bin/agentmux, a link.
LAUNCHER="$REPO_ROOT/scripts/linux-tarball-launcher.sh"
mkdir -p "$W/tb/AgentMux/usr/bin" "$W/tb/bin" "$W/tb/other"
cp "$LAUNCHER" "$W/tb/AgentMux/agentmux.sh"
printf '#!/bin/sh
echo "launched: $* stable=$AGENTMUX_STABLE_EXE libs=$LD_LIBRARY_PATH"
' > "$W/tb/AgentMux/usr/bin/agentmux-launcher"
chmod +x "$W/tb/AgentMux/agentmux.sh" "$W/tb/AgentMux/usr/bin/agentmux-launcher"
TB="$(cd -P "$W/tb" && pwd)"
ln -s "$TB/AgentMux/agentmux.sh" "$W/tb/bin/agentmux"
expect "the tarball launcher run directly" 0 "launched: a b stable=$TB/AgentMux/agentmux.sh libs=$TB/AgentMux/usr/bin" "$W/tb/AgentMux/agentmux.sh" a b
expect "the tarball launcher through a link in another folder (the installer's ~/.local/bin/agentmux)" 0 "launched: a b stable=$TB/AgentMux/agentmux.sh libs=$TB/AgentMux/usr/bin" "$W/tb/bin/agentmux" a b
ln -s ../AgentMux/agentmux.sh "$W/tb/other/rel"
expect "the tarball launcher through a relative link" 0 "launched: x stable=$TB/AgentMux/agentmux.sh" "$W/tb/other/rel" x
ln -s "$TB/other/rel" "$W/tb/bin/chained"
expect "the tarball launcher through a link to a link" 0 "launched: y stable=$TB/AgentMux/agentmux.sh" "$W/tb/bin/chained" y
expect "the tarball launcher through a link, run by a PATH lookup" 0 "launched: z stable=$TB/AgentMux/agentmux.sh" env PATH="$W/tb/bin:$PATH" agentmux z

# The same launcher with the desktop-entry writer and its assets beside it, as the tarball ships them: a start writes the
# app-menu entry and icons, pointing at ~/.local/bin/agentmux when that is a link to this script; it writes nothing a second
# time; a new version replaces the older entry of the same file; a tarball without the writer still starts.
mkdir -p "$W/de/AgentMux/usr/bin" "$W/de/AgentMux/usr/share/agentmux" "$W/de/AgentMux/assets" "$W/de/home/.local/bin"
cp "$LAUNCHER" "$W/de/AgentMux/agentmux.sh"
cp "$REPO_ROOT/scripts/install-linux-desktop.sh" "$W/de/AgentMux/install-linux-desktop.sh"
cp -R "$REPO_ROOT/assets/linux" "$W/de/AgentMux/assets/linux"
printf '#!/bin/sh
echo "launched: $*"
' > "$W/de/AgentMux/usr/bin/agentmux-launcher"
chmod +x "$W/de/AgentMux/agentmux.sh" "$W/de/AgentMux/install-linux-desktop.sh" "$W/de/AgentMux/usr/bin/agentmux-launcher"
echo 1.2.3 > "$W/de/AgentMux/usr/share/agentmux/VERSION"
echo stable > "$W/de/AgentMux/usr/share/agentmux/CHANNEL"
DE="$(cd -P "$W/de" && pwd)"
DAPPS="$DE/home/.local/share/applications"
ln -s "$DE/AgentMux/agentmux.sh" "$DE/home/.local/bin/agentmux"
expect "a start through the link still starts the app" 0 "launched: a" env HOME="$DE/home" "$DE/home/.local/bin/agentmux" a
if [ -f "$DAPPS/agentmux-stable-1.2.3.desktop" ]; then pass "a start writes the app-menu entry"; else fail "a start writes the app-menu entry"; fi
if grep -qx "Exec=\"$DE/home/.local/bin/agentmux\" %F" "$DAPPS/agentmux-stable-1.2.3.desktop" 2> /dev/null; then pass "the entry starts ~/.local/bin/agentmux"; else fail "the entry starts ~/.local/bin/agentmux: $(grep '^Exec=' "$DAPPS/agentmux-stable-1.2.3.desktop" 2> /dev/null)"; fi
if grep -qx "StartupWMClass=agentmux-stable-1.2.3" "$DAPPS/agentmux-stable-1.2.3.desktop" 2> /dev/null; then pass "the entry's window class is the app id the window gets"; else fail "the entry's window class"; fi
if [ -f "$DE/home/.local/share/icons/hicolor/256x256/apps/agentmux.png" ]; then pass "a start installs the icons"; else fail "a start installs the icons"; fi
touch -d '2020-01-01' "$DAPPS/agentmux-stable-1.2.3.desktop"
env HOME="$DE/home" "$DE/home/.local/bin/agentmux" b > /dev/null 2>&1
if [ "$(date -r "$DAPPS/agentmux-stable-1.2.3.desktop" +%Y)" = 2020 ]; then pass "a second start leaves the entry alone"; else fail "a second start leaves the entry alone"; fi
echo 1.2.4 > "$DE/AgentMux/usr/share/agentmux/VERSION"
printf '[Desktop Entry]
Exec="/somewhere/else" %%F
' > "$DAPPS/agentmux-dev-x.desktop"
env HOME="$DE/home" "$DE/home/.local/bin/agentmux" c > /dev/null 2>&1
if [ -f "$DAPPS/agentmux-stable-1.2.4.desktop" ] && [ ! -e "$DAPPS/agentmux-stable-1.2.3.desktop" ]; then pass "a new version's entry replaces the older one of the same file"; else fail "a new version's entry replaces the older one: $(ls "$DAPPS")"; fi
if [ -f "$DAPPS/agentmux-dev-x.desktop" ]; then pass "an entry that starts another file stays"; else fail "an entry that starts another file stays"; fi
# The channel in the app id is the one the window advertises: AGENTMUX_CHANNEL, else the one an upgrade recorded in this folder
# (agentmux-channel), else the build's own. A recorded value that is not a plain name is ignored.
rec() { # <recorded text> <env channel or ""> -> the entries written
    rm -rf "$DE/home/.local/share"
    if [ -n "$1" ]; then printf '%s\n' "$1" > "$DE/AgentMux/agentmux-channel"; else rm -f "$DE/AgentMux/agentmux-channel"; fi
    if [ -n "$2" ]; then env HOME="$DE/home" AGENTMUX_CHANNEL="$2" "$DE/home/.local/bin/agentmux" r > /dev/null 2>&1; else env -u AGENTMUX_CHANNEL HOME="$DE/home" "$DE/home/.local/bin/agentmux" r > /dev/null 2>&1; fi
    ls "$DAPPS" 2> /dev/null | grep -E '^agentmux-.*[.]desktop$' | grep -v '^agentmux-links' | tr '\n' ' '
}
[ "$(rec 'local-main-7' '')" = "agentmux-local-main-7-1.2.4.desktop " ] && pass "a recorded channel names the entry" || fail "a recorded channel names the entry: $(rec 'local-main-7' '')"
[ "$(rec 'local-main-7' 'envch')" = "agentmux-envch-1.2.4.desktop " ] && pass "AGENTMUX_CHANNEL wins over the recorded channel" || fail "AGENTMUX_CHANNEL wins: $(rec 'local-main-7' 'envch')"
[ "$(rec '  nightly  ' '')" = "agentmux-nightly-1.2.4.desktop " ] && pass "a recorded channel's surrounding whitespace is dropped" || fail "recorded whitespace: $(rec '  nightly  ' '')"
[ "$(rec '../evil' '')" = "agentmux-stable-1.2.4.desktop " ] && pass "a recorded value with a slash is ignored" || fail "a recorded value with a slash: $(rec '../evil' '')"
[ "$(rec 'a b!' '')" = "agentmux-stable-1.2.4.desktop " ] && pass "a recorded value with other characters is ignored" || fail "a recorded value with other characters: $(rec 'a b!' '')"
[ "$(rec '   ' '')" = "agentmux-stable-1.2.4.desktop " ] && pass "an empty record falls back to the build's channel" || fail "an empty record: $(rec '   ' '')"
rm -f "$DE/AgentMux/agentmux-channel"
rm -f "$DE/AgentMux/install-linux-desktop.sh"; rm -rf "$DE/home/.local/share"
expect "a tarball without the entry writer still starts" 0 "launched: d" env HOME="$DE/home" "$DE/home/.local/bin/agentmux" d
[ ! -e "$DAPPS" ] && pass "and writes no entry" || fail "and writes no entry"
expect "--version writes nothing" 0 "launched: --version" env HOME="$DE/home" "$DE/AgentMux/agentmux.sh" --version

# agentmux.sh --uninstall: takes out the entries, icons, link handler, ~/.local/bin/agentmux link and (at the installer's own
# location) the folder; keeps the other AgentMux's entries, the data and the keyring unless --purge.
unset XDG_CONFIG_HOME # the fixtures keep mimeapps.list under their own HOME/.config; a runner may point it elsewhere
mk_un() { # <name> -> a portable folder at the installer's location, as install.sh leaves it, with home and a start done
    local R="$W/$1"; rm -rf "$R"
    mkdir -p "$R/home/.local/share/agentmux/AgentMux/usr/bin" "$R/home/.local/share/agentmux/AgentMux/usr/share/agentmux" "$R/home/.local/share/agentmux/AgentMux/assets" "$R/home/.local/bin" "$R/home/.agentmux" "$R/home/.config"
    local F="$R/home/.local/share/agentmux/AgentMux"
    cp "$LAUNCHER" "$F/agentmux.sh"; cp "$REPO_ROOT/scripts/install-linux-desktop.sh" "$F/install-linux-desktop.sh"
    cp -R "$REPO_ROOT/assets/linux" "$F/assets/linux"
    printf '#!/bin/sh\necho "launched: $*"\n' > "$F/usr/bin/agentmux-launcher"
    chmod +x "$F/agentmux.sh" "$F/install-linux-desktop.sh" "$F/usr/bin/agentmux-launcher"
    echo 3.4.5 > "$F/usr/share/agentmux/VERSION"; echo stable > "$F/usr/share/agentmux/CHANNEL"
    ln -s "$F/agentmux.sh" "$R/home/.local/bin/agentmux"
    echo precious > "$R/home/.agentmux/keep.txt"
    env HOME="$R/home" "$R/home/.local/bin/agentmux" start > /dev/null 2>&1
    printf '[Default Applications]\nx-scheme-handler/agentmux=agentmux-links.desktop\ntext/plain=other.desktop\n[Added Associations]\nx-scheme-handler/agentmux=agentmux-links.desktop;other.desktop;\n' > "$R/home/.config/mimeapps.list"
    mkdir -p "$R/home/.config/autostart"
    printf '[Desktop Entry]\nType=Application\nExec="%s" --background\n' "$F/agentmux.sh" > "$R/home/.config/autostart/agentmux.desktop"
    echo "$R"
}
UN="$(mk_un un1)"; UNH="$UN/home"; UNA="$UNH/.local/share/applications"; UNF="$UNH/.local/share/agentmux/AgentMux"
[ -f "$UNA/agentmux-stable-3.4.5.desktop" ] && [ -f "$UNA/agentmux-links.desktop" ] && pass "uninstall fixture: a start wrote the entry and the links entry" || fail "uninstall fixture: $(ls "$UNA" 2> /dev/null)"
printf '[Desktop Entry]\nExec="/somewhere/else" %%F\n' > "$UNA/agentmux-dev-x.desktop"
expect "--uninstall --dry-run lists what it would remove" 0 "would remove $UNA/agentmux-stable-3.4.5.desktop" env HOME="$UNH" "$UNH/.local/bin/agentmux" --uninstall --dry-run
[ -f "$UNA/agentmux-stable-3.4.5.desktop" ] && [ -f "$UNA/agentmux-links.desktop" ] && [ -L "$UNH/.local/bin/agentmux" ] && [ -d "$UNF" ] && grep -q 'agentmux-links' "$UNH/.config/mimeapps.list" && pass "a dry run changes nothing" || fail "a dry run changes nothing"
expect "--uninstall with an unknown option is refused" 2 "unknown option" env HOME="$UNH" "$UNH/.local/bin/agentmux" --uninstall --nope
expect "--purge with no terminal and no --yes is refused" 1 "run it in a terminal to be asked, or add --yes" env HOME="$UNH" "$UNH/.local/bin/agentmux" --uninstall --purge < /dev/null
[ -d "$UNH/.agentmux" ] && [ -L "$UNH/.local/bin/agentmux" ] && [ -f "$UNA/agentmux-stable-3.4.5.desktop" ] && pass "and removes nothing" || fail "a refused --purge removed something"
un_out="$(env HOME="$UNH" "$UNH/.local/bin/agentmux" --uninstall 2>&1)"; un_rc=$?
[ "$un_rc" = 0 ] && pass "--uninstall succeeds" || fail "--uninstall exit $un_rc: $un_out"
[ ! -e "$UNA/agentmux-stable-3.4.5.desktop" ] && [ ! -e "$UNA/agentmux-links.desktop" ] && pass "it removes this install's entry and the links entry" || fail "entries left: $(ls "$UNA")"
[ -f "$UNA/agentmux-dev-x.desktop" ] && pass "an entry that starts another file stays" || fail "the other entry was removed"
[ -f "$UNH/.local/share/icons/hicolor/256x256/apps/agentmux.png" ] && printf '%s' "$un_out" | grep -qF "kept the icons" && pass "the icons stay while another AgentMux entry needs them, and it says so" || fail "icons: $un_out"
grep -q 'x-scheme-handler/agentmux=agentmux-links' "$UNH/.config/mimeapps.list" && fail "the link handler still names the removed entry: $(cat "$UNH/.config/mimeapps.list")" || pass "the agentmux:// handler no longer names the removed entry"
grep -qx 'text/plain=other.desktop' "$UNH/.config/mimeapps.list" && grep -qx 'x-scheme-handler/agentmux=other.desktop;' "$UNH/.config/mimeapps.list" && pass "other handlers in mimeapps.list stay" || fail "mimeapps.list: $(cat "$UNH/.config/mimeapps.list")"
[ ! -e "$UNH/.config/autostart/agentmux.desktop" ] && pass "the start-at-login entry that runs this install is removed" || fail "the start-at-login entry is still there"
[ ! -e "$UNH/.local/bin/agentmux" ] && [ ! -L "$UNH/.local/bin/agentmux" ] && pass "the ~/.local/bin/agentmux link is removed" || fail "the link is still there"
[ ! -e "$UNF" ] && pass "the program folder at the installer's location is removed" || fail "the program folder is still there"
[ "$(cat "$UNH/.agentmux/keep.txt" 2> /dev/null)" = precious ] && printf '%s' "$un_out" | grep -qF "Kept: your data in $UNH/.agentmux" && pass "the data stays and the output says so" || fail "data/keep message: $un_out"
# A running AgentMux (a process started from the folder's usr/bin) stops the uninstall before it removes anything.
if [ -d /proc/self ]; then
    UN="$(mk_un un4)"; UNH="$UN/home"; UNF="$UNH/.local/share/agentmux/AgentMux"
    cp "$(command -v bash)" "$UNF/usr/bin/agentmux-running"; "$UNF/usr/bin/agentmux-running" -c 'read -r x' < <(sleep 60) & un_pid=$!
    sleep 1
    expect "--uninstall refuses while AgentMux runs from the folder" 1 "AgentMux is running" env HOME="$UNH" "$UNH/.local/bin/agentmux" --uninstall
    [ -d "$UNF" ] && [ -L "$UNH/.local/bin/agentmux" ] && pass "and removes nothing" || fail "a refused uninstall removed something"
    expect "--uninstall --dry-run still lists it" 0 "would remove $UNF" env HOME="$UNH" "$UNH/.local/bin/agentmux" --uninstall --dry-run
    kill "$un_pid" 2> /dev/null; wait "$un_pid" 2> /dev/null
fi
# With no other AgentMux entry left the icons go too; --purge --yes deletes the data and asks the keyring tool to clear.
UN="$(mk_un un2)"; UNH="$UN/home"; UNA="$UNH/.local/share/applications"
# --purge deletes ~/.agentmux, which every install and dev build of the user shares: it is refused while any AgentMux
# process runs, from any folder. The proc folder is a made-up one here, so a real AgentMux on this machine does not matter.
mkdir -p "$UN/fakeproc/4242" "$UN/fakeproc/4300"
ln -s "/opt/other-install/usr/bin/agentmux-srv-9.9.9-linux.x64" "$UN/fakeproc/4242/exe"
ln -s "/usr/bin/bash" "$UN/fakeproc/4300/exe"
expect "--purge --yes is refused while another AgentMux runs" 1 "AgentMux is running" env HOME="$UNH" AGENTMUX_UNINSTALL_PROC="$UN/fakeproc" "$UNH/.local/bin/agentmux" --uninstall --purge --yes
un_out="$(env HOME="$UNH" AGENTMUX_UNINSTALL_PROC="$UN/fakeproc" "$UNH/.local/bin/agentmux" --uninstall --purge --yes 2>&1)"
printf '%s' "$un_out" | grep -qF "4242 /opt/other-install/usr/bin/agentmux-srv-9.9.9-linux.x64" && ! printf '%s' "$un_out" | grep -qF "4300" && pass "and names the AgentMux process, not other programs" || fail "process list: $un_out"
[ -d "$UNH/.agentmux" ] && [ -d "$UNH/.local/share/agentmux/AgentMux" ] && pass "and removes nothing" || fail "a refused --purge removed something"
expect "--purge --dry-run is not refused while another AgentMux runs" 0 "would remove $UNH/.agentmux" env HOME="$UNH" AGENTMUX_UNINSTALL_PROC="$UN/fakeproc" "$UNH/.local/bin/agentmux" --uninstall --purge --dry-run
expect "a plain --uninstall is not held back by another AgentMux that runs elsewhere" 0 "Kept: your data" env HOME="$UNH" AGENTMUX_UNINSTALL_PROC="$UN/fakeproc" "$UNH/.local/bin/agentmux" --uninstall
UN="$(mk_un un2)"; UNH="$UN/home"; UNA="$UNH/.local/share/applications"
mkdir -p "$UN/bin" "$UN/emptyproc"; printf '#!/bin/sh\necho "$*" > "%s/secret-tool.args"\n' "$UN" > "$UN/bin/secret-tool"; chmod +x "$UN/bin/secret-tool"
un_out="$(env HOME="$UNH" PATH="$UN/bin:$PATH" AGENTMUX_UNINSTALL_PROC="$UN/emptyproc" "$UNH/.local/bin/agentmux" --uninstall --purge --yes 2>&1)"
[ ! -e "$UNH/.local/share/icons/hicolor/256x256/apps/agentmux.png" ] && [ ! -e "$UNH/.local/share/icons/hicolor/scalable/apps/agentmux.svg" ] && pass "the icons are removed when no other entry needs them" || fail "icons left: $un_out"
[ ! -e "$UNH/.agentmux" ] && pass "--purge --yes deletes the data folder" || fail "--purge left the data: $un_out"
[ "$(cat "$UN/secret-tool.args" 2> /dev/null)" = "clear service agentmux" ] && pass "--purge asks the keyring tool to clear the AgentMux entries" || fail "keyring call: $(cat "$UN/secret-tool.args" 2> /dev/null)"
# A link to another file, and a folder unpacked by hand, are left alone.
UN="$(mk_un un3)"; UNH="$UN/home"; UNF="$UNH/.local/share/agentmux/AgentMux"
rm -f "$UNH/.local/bin/agentmux"; ln -s /somewhere/else/agentmux.sh "$UNH/.local/bin/agentmux"
mv "$UNF" "$UN/unpacked"
un_out="$(env HOME="$UNH" "$UN/unpacked/agentmux.sh" --uninstall 2>&1)"
printf '[Desktop Entry]\nExec="/elsewhere/agentmux.sh" --background\n' > "$UNH/.config/autostart/agentmux.desktop"
printf '[Default Applications]\nx-scheme-handler/agentmux=foo-agentmux-links.desktop\n' > "$UNH/.config/mimeapps.list"
un_out="$(env HOME="$UNH" "$UN/unpacked/agentmux.sh" --uninstall 2>&1)"
[ -f "$UNH/.config/autostart/agentmux.desktop" ] && pass "a start-at-login entry that runs another install stays" || fail "the other install's start-at-login entry was removed"
grep -qx 'x-scheme-handler/agentmux=foo-agentmux-links.desktop' "$UNH/.config/mimeapps.list" && ! printf '%s' "$un_out" | grep -qF "dropped agentmux-links" && pass "a handler that only ends like the links entry is not touched" || fail "similar handler: $(cat "$UNH/.config/mimeapps.list") / $un_out"
[ -L "$UNH/.local/bin/agentmux" ] && pass "a ~/.local/bin/agentmux that links to another file stays" || fail "the other link was removed"
[ -d "$UN/unpacked" ] && printf '%s' "$un_out" | grep -qF "rm -rf '$UN/unpacked'" && pass "a folder unpacked by hand is kept, with the command to delete it" || fail "unpacked folder: $un_out"

# An in-app upgrade unpacks the new version beside the old folder and starts it: ~/.local/bin/agentmux follows it, so the
# command and the app-menu entry start the new version, and --uninstall still finds both folders.
UN="$(mk_un up1)"; UNH="$UN/home"; UNA="$UNH/.local/share/applications"; UNP="$UNH/.local/share/agentmux"
cp -R "$UNP/AgentMux" "$UNP/AgentMux-3.4.6"; echo 3.4.6 > "$UNP/AgentMux-3.4.6/usr/share/agentmux/VERSION"
env HOME="$UNH" "$UNP/AgentMux-3.4.6/agentmux.sh" start > /dev/null 2>&1
[ "$(readlink "$UNH/.local/bin/agentmux")" = "$UNP/AgentMux/agentmux.sh" ] && pass "a start alone leaves the command on the version that works" || fail "the command moved before the new version was up"
env HOME="$UNH" "$UNP/AgentMux-3.4.6/agentmux.sh" --follow-upgrade > /dev/null 2>&1
[ "$(readlink "$UNH/.local/bin/agentmux")" = "$UNP/AgentMux-3.4.6/agentmux.sh" ] && pass "once the upgraded version is up, the command moves to it" || fail "the command still starts $(readlink "$UNH/.local/bin/agentmux")"
grep -qx "Exec=\"$UNH/.local/bin/agentmux\" %F" "$UNA/agentmux-stable-3.4.6.desktop" 2> /dev/null && [ ! -e "$UNA/agentmux-stable-3.4.5.desktop" ] && pass "and the app-menu entry is the new version's, through the command" || fail "entries: $(ls "$UNA")"
env HOME="$UNH" "$UNP/AgentMux/agentmux.sh" --follow-upgrade > /dev/null 2>&1
[ "$(readlink "$UNH/.local/bin/agentmux")" = "$UNP/AgentMux-3.4.6/agentmux.sh" ] && pass "a start of the older version leaves the command on the newer one" || fail "an older version took the command back"
mkdir -p "$UN/elsewhere"; cp -R "$UNP/AgentMux-3.4.6" "$UN/elsewhere/AgentMux-3.4.7"; echo 3.4.7 > "$UN/elsewhere/AgentMux-3.4.7/usr/share/agentmux/VERSION"
env HOME="$UNH" "$UN/elsewhere/AgentMux-3.4.7/agentmux.sh" --follow-upgrade > /dev/null 2>&1
[ "$(readlink "$UNH/.local/bin/agentmux")" = "$UNP/AgentMux-3.4.6/agentmux.sh" ] && pass "a folder that is not beside the linked one leaves the command alone" || fail "a folder elsewhere took the command"
un_out="$(env HOME="$UNH" "$UNH/.local/bin/agentmux" --uninstall 2>&1)"
[ ! -e "$UNP/AgentMux-3.4.6" ] && [ ! -e "$UNP/AgentMux" ] && [ ! -L "$UNH/.local/bin/agentmux" ] && pass "--uninstall after an upgrade removes both program folders and the command" || fail "left after --uninstall: $(ls "$UNP" 2> /dev/null): $un_out"

# --uninstall run from a version the command does not point at deletes the folder it does point at: the command goes too.
UN="$(mk_un up2)"; UNH="$UN/home"; UNA="$UNH/.local/share/applications"; UNP="$UNH/.local/share/agentmux"
cp -R "$UNP/AgentMux" "$UNP/AgentMux-3.4.6"; echo 3.4.6 > "$UNP/AgentMux-3.4.6/usr/share/agentmux/VERSION"
expect "--uninstall from another version lists the command" 0 "would remove $UNH/.local/bin/agentmux" env HOME="$UNH" "$UNP/AgentMux-3.4.6/agentmux.sh" --uninstall --dry-run
[ -L "$UNH/.local/bin/agentmux" ] && pass "and its dry run keeps it" || fail "a dry run removed the command"
un_out="$(env HOME="$UNH" "$UNP/AgentMux-3.4.6/agentmux.sh" --uninstall 2>&1)"
[ ! -L "$UNH/.local/bin/agentmux" ] && pass "and --uninstall removes the command, which would be left dangling" || fail "the command is left: $(readlink "$UNH/.local/bin/agentmux"): $un_out"
[ ! -e "$UNA/agentmux-stable-3.4.5.desktop" ] && [ ! -e "$UNA/agentmux-links.desktop" ] && pass "and the entries that go through it" || fail "entries left: $(ls "$UNA")"

# The installer's own step after unpacking the portable tarball: the entry is written for the version in the tarball and
# points at ~/.local/bin/agentmux; a tarball without the writer adds nothing and does not fail.
reg_out="$( HOME="$DE/home2"; mkdir -p "$HOME/.local/bin"; say() { echo "$*"; }
    eval "$(sed -n '/^register_linux_desktop_entry() {/,/^}/p' "$SCRIPT")"
    cp "$REPO_ROOT/scripts/install-linux-desktop.sh" "$DE/AgentMux/install-linux-desktop.sh"
    register_linux_desktop_entry "$DE/AgentMux"; echo "rc=$?"
    rm -f "$DE/AgentMux/install-linux-desktop.sh"; register_linux_desktop_entry "$DE/AgentMux"; echo "rc=$?" )"
printf '%s' "$reg_out" | grep -qF "added AgentMux to your app launcher" && pass "install.sh adds the app-launcher entry after unpacking" || fail "install.sh adds the app-launcher entry: $reg_out"
grep -qx "Exec=\"$DE/home2/.local/bin/agentmux\" %F" "$DE/home2/.local/share/applications/agentmux-stable-1.2.4.desktop" 2> /dev/null && pass "install.sh's entry starts ~/.local/bin/agentmux" || fail "install.sh's entry starts ~/.local/bin/agentmux"
[ "$(printf '%s' "$reg_out" | grep -c '^rc=0$')" = 2 ] && pass "a tarball without the writer is not an error" || fail "a tarball without the writer is not an error: $reg_out"

echo
if [ "$FAILS" = 0 ]; then echo "all passed"; else echo "$FAILS failed"; exit 1; fi
