#!/bin/sh
# agentmux-install: install AgentMux on Linux or macOS from a terminal.
#
#   curl -fsSL https://agentmux.ai/install.sh | sh
#
# It uses the system's own package manager when there is one, so updates come from it:
#   Linux  apt, dnf or zypper: adds the signed repository at packages.agentmux.ai, installs `agentmux`
#   macOS  Homebrew (once the agentmuxai/homebrew-tap cask exists): brew install --cask agentmuxai/tap/agentmux
# and otherwise downloads a release file and checks it against the release's signed manifest:
#   Linux  the portable tarball, into ~/.local/share/agentmux (no root)
#   macOS  the .dmg, copied to /Applications (or ~/Applications)
#
# With --headless it installs AgentMux Headless (no desktop app: it runs in the background and its web UI is a browser on
# its own loopback address) from the same signed release, into ~/.agentmux/headless, on Linux x64 or arm64 and macOS arm64
# (there is no Intel Mac Headless package). --server is the same option under its old name, accepted for two more releases.
#
# Plain text, no prompts, ASCII only. Run it with --help for the options.
# Design: docs/specs/SPEC_ONE_COMMAND_INSTALL_ALL_PLATFORMS_2026_11_01.md
# The server package: docs/specs/SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI_2026_11_12.md
set -eu

SCRIPT_VERSION="1"
REPO="agentmuxai/agentmux"
RELEASES="https://github.com/$REPO/releases"
PKG_HOST="https://packages.agentmux.ai"
TAP_CASK_URL="https://raw.githubusercontent.com/agentmuxai/homebrew-tap/main/Casks/agentmux.rb"
# The public keys the app pins to verify a release (crates/common/update-keys.json), as "<id>:<base64 of the 32 raw bytes>".
# scripts/install/install.test.sh fails when this and that file disagree.
UPDATE_KEYS="k1:m9HRZ4UOiBU2vyrjlHXj1D0CjfhAazI2DGdII9JSJLE="
# The first release that carries AgentMux-<v>-envelope.json.sshsig, the same envelope signed by the same key in SSH signature
# form, which the system's ssh-keygen can check where its openssl cannot (a stock Mac). From this release on, a release
# without it is refused on a system that can only check that way: never a quiet fall back to hashes. scripts/release-manifest.mjs
# has the same value (SSHSIG_FLOOR) and scripts/install/install.test.sh fails when they differ.
SSHSIG_FLOOR="0.60.31"
SSHSIG_NAMESPACE="agentmux-release"

DRY_RUN=0
FORCE=0
NO_LAUNCH=0
REQUIRE_SIGNATURE=0
MODIFY_PATH=1
SERVER=0
SETUP=0
METHOD=auto
VERSION=""
TMP=""

say() { printf 'agentmux-install: %s\n' "$*"; }
die() { printf 'agentmux-install: error: %s\n' "$*" >&2; exit 1; }
# Print a command, then run it unless this is a dry run.
run() {
    printf '+ %s\n' "$*"
    if [ "$DRY_RUN" = 0 ]; then "$@" < /dev/null; fi
}
cleanup() { if [ -n "$TMP" ]; then rm -rf "$TMP"; fi; }
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

usage() {
    cat <<'EOF'
agentmux-install: install AgentMux on Linux or macOS.

Usage: install.sh [options]

  --version <x.y.z>         install this release (default: the latest)
  --method <m>              auto (default), package-manager or download
  --dry-run                 print what it would do and change nothing
  --no-launch               do not start AgentMux when done
  --force                   install even if AgentMux is already installed
  --require-signature       fail when the release's signature cannot be checked here
  --no-modify-path          do not add ~/.local/bin to the PATH in your shell's startup file (it is added by default,
                            when it is not on the PATH already)
  --headless                install AgentMux Headless (no desktop app) into ~/.agentmux/headless, from the signed release
                            (Linux x64 and arm64, macOS arm64)
  --setup                   with --headless: then run  agentmux setup --yes --no-open  (a user service that starts at login)
  --help                    this text

Environment: AGENTMUX_INSTALL_ROOT is a prefix for the paths it looks at (used by its tests).
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version) [ $# -ge 2 ] || die "--version needs a value"; VERSION="$2"; shift 2 ;;
        --version=*) VERSION="${1#--version=}"; shift ;;
        --method) [ $# -ge 2 ] || die "--method needs a value"; METHOD="$2"; shift 2 ;;
        --method=*) METHOD="${1#--method=}"; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        --no-launch) NO_LAUNCH=1; shift ;;
        --force) FORCE=1; shift ;;
        --require-signature) REQUIRE_SIGNATURE=1; shift ;;
        --no-modify-path) MODIFY_PATH=0; shift ;;
        --headless | --server) SERVER=1; shift ;; # --server: the name before the rename, kept for two releases
        --setup) SETUP=1; shift ;;
        --interactive) shift ;; # accepted and ignored: this script never prompts
        --help | -h) usage; exit 0 ;;
        *) die "unknown option: $1 (try --help)" ;;
    esac
done

case "$METHOD" in auto | package-manager | download) ;; *) die "--method is auto, package-manager or download" ;; esac
if [ "$SERVER" = 1 ] && [ "$METHOD" = package-manager ]; then die "--headless installs from the release download: it has no package-manager method"; fi
if [ "$SETUP" = 1 ] && [ "$SERVER" = 0 ]; then die "--setup is for --headless"; fi
if [ -n "$VERSION" ]; then
    printf '%s' "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.]+)?$' || die "--version must look like 0.60.14"
fi

ROOT="${AGENTMUX_INSTALL_ROOT:-}"

# ---- the platform ----
OS_RAW="${AGENTMUX_INSTALL_OS:-$(uname -s)}"
case "$OS_RAW" in
    Linux) OS=linux ;;
    Darwin) OS=macos ;;
    MINGW* | MSYS* | CYGWIN*) die "this is Windows: run  irm https://agentmux.ai/install.ps1 | iex  in PowerShell" ;;
    *) die "unsupported system: $OS_RAW" ;;
esac
ARCH_RAW="${AGENTMUX_INSTALL_ARCH:-$(uname -m)}"
case "$ARCH_RAW" in
    x86_64 | amd64) ARCH=x86_64 ;;
    arm64 | aarch64) ARCH=arm64 ;;
    *) die "unsupported processor: $ARCH_RAW" ;;
esac
# The desktop app has no arm64 Linux or Intel Mac build; Headless has Linux x64, Linux arm64 and macOS arm64
# (the release builds no Intel Mac Headless).
if [ "$SERVER" = 0 ] && [ "$OS" = linux ] && [ "$ARCH" != x86_64 ]; then die "there is no arm64 Linux build yet"; fi
if [ "$SERVER" = 0 ] && [ "$OS" = macos ] && [ "$ARCH" != arm64 ]; then die "there is no Intel Mac build: AgentMux for macOS needs Apple Silicon"; fi
if [ "$SERVER" = 1 ] && [ "$OS" = macos ] && [ "$ARCH" != arm64 ]; then die "there is no Intel Mac Headless package: AgentMux Headless for macOS needs Apple Silicon (Linux x64 and arm64 have one)"; fi

# ---- tools ----
have() { command -v "$1" > /dev/null 2>&1; }

# Say why a download failed. curl exits 77 when it cannot read the CA bundle and 60 when it cannot check the server's
# certificate against it; wget exits 5 for the same. A system with no ca-certificates package fails every download this way.
net_die() { # <what failed> <the tool's exit code> <curl or wget>
    case "$3:$2" in
        curl:60 | curl:77 | wget:5)
            die "$1: $3 cannot check the server's certificate (error $2), which usually means the ca-certificates package is not installed. Install it (for example: sudo apt-get install ca-certificates, or sudo dnf install ca-certificates) and run this again"
            ;;
    esac
    die "$1"
}

fetch() { # fetch <url or absolute path> <file>
    case "$1" in
        /*) cp "$1" "$2" ;; # a local file: the tests' fixtures
        *)
            if have curl; then
                rc=0
                curl -fsSL --proto '=https' --tlsv1.2 -o "$2" "$1" || rc=$?
                [ "$rc" = 0 ] || net_die "could not download $1" "$rc" curl
            elif have wget; then
                rc=0
                wget -q --https-only -O "$2" "$1" || rc=$?
                [ "$rc" = 0 ] || net_die "could not download $1" "$rc" wget
            else die "curl or wget is needed"
            fi
            ;;
    esac
}

sha256_of() {
    if have sha256sum; then sha256sum < "$1" | cut -d ' ' -f 1
    elif have shasum; then shasum -a 256 < "$1" | cut -d ' ' -f 1
    elif have openssl; then openssl dgst -sha256 < "$1" | sed 's/^.*= //'
    else die "sha256sum, shasum or openssl is needed to check the download"
    fi
}

SUDO=""
need_root_tool() {
    if [ "$(id -u)" != 0 ]; then
        if [ "$DRY_RUN" = 0 ]; then have sudo || die "this needs root and sudo is not installed: run it as root"; fi
        SUDO="sudo"
    fi
}

mktmp() { if [ -z "$TMP" ]; then TMP="$(mktemp -d)"; fi; }

# Put a file from the package host in a system folder.
fetch_to_system() { # <url> <destination>
    printf '+ fetch %s -> %s\n' "$1" "$2"
    if [ "$DRY_RUN" = 0 ]; then
        mktmp
        fetch "$1" "$TMP/fetched"
        $SUDO install -D -m 0644 "$TMP/fetched" "$2"
    fi
}

# ---- is it already installed? ----
installed_how() {
    if [ "$OS" = linux ]; then
        if have dpkg-query && dpkg-query -W -f='${Status}' agentmux 2> /dev/null | grep -q 'install ok installed'; then echo "an apt/dpkg package"; return; fi
        if have rpm && rpm -q agentmux > /dev/null 2>&1; then echo "an rpm package"; return; fi
        if [ -d "$ROOT/opt/agentmux" ]; then echo "a package or portable copy in /opt/agentmux"; return; fi
        if [ -x "$ROOT$HOME/.local/share/agentmux/AgentMux/agentmux.sh" ]; then echo "the portable copy in ~/.local/share/agentmux"; return; fi
    else
        if [ -d "$ROOT/Applications/AgentMux.app" ]; then echo "/Applications/AgentMux.app"; return; fi
        if [ -d "$ROOT$HOME/Applications/AgentMux.app" ]; then echo "~/Applications/AgentMux.app"; return; fi
    fi
}

ALREADY=""
if [ "$SERVER" = 0 ]; then ALREADY="$(installed_how || true)"; fi
if [ -n "$ALREADY" ] && [ "$FORCE" = 0 ]; then
    say "AgentMux is already installed ($ALREADY). It updates the way it was installed: from its version panel, or your package manager."
    say "Nothing changed. Use --force to install anyway."
    exit 0
fi

# ---- the release, and checking what is downloaded ----
# 1 when the version was not asked for (it is "the latest") and the network's latest is below the SSH-signature floor this script
# ships with. A "latest" can never be older than a release the script itself knows exists, so nothing the network says on its own
# moves an install to a release that could only be checked by its hashes: it is installed only if its Ed25519 signature is checked.
STALE_LATEST=0
stale_latest_message() {
    printf '%s' "the latest release the network gives ($VERSION) is older than ${AGENTMUX_INSTALL_SSHSIG_FLOOR:-$SSHSIG_FLOOR}, which this script ships with, and its signature cannot be checked here (this system's openssl cannot check Ed25519, and releases that old carry no SSH signature): not installing. Give the version with --version to install an older release on purpose, or install OpenSSL 3 and run this again"
}
resolve_version() {
    if [ -n "$VERSION" ]; then return; fi
    have curl || die "curl is needed to find the latest release (or pass --version)"
    rc=0
    url="$(curl -fsSLI --proto '=https' -o /dev/null -w '%{url_effective}' "$RELEASES/latest")" || rc=$?
    [ "$rc" = 0 ] || net_die "could not look up the latest release" "$rc" curl
    VERSION="${url##*/v}"
    printf '%s' "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.]+)?$' || die "the latest release's address ($url) is not a version"
    if ! version_at_least "$VERSION" "${AGENTMUX_INSTALL_SSHSIG_FLOOR:-$SSHSIG_FLOOR}"; then
        STALE_LATEST=1
        can_check_signature || die "$(stale_latest_message)"
    fi
}

# The openssl that checks signatures. The Ed25519 check needs OpenSSL 3 (pkeyutl -rawin). A stock Mac's /usr/bin/openssl is
# LibreSSL 3.3.x, which cannot (LibreSSL has Ed25519 from 3.7, and no -rawin); a Mac with Homebrew or MacPorts usually has an
# OpenSSL 3 that is not first on the PATH, so the PATH's openssl is tried first and then those places. Nothing is installed.
OPENSSL=""
OPENSSL_PLACES="${AGENTMUX_INSTALL_OPENSSL_PLACES:-/opt/homebrew/opt/openssl@3/bin/openssl /usr/local/opt/openssl@3/bin/openssl /opt/homebrew/bin/openssl /usr/local/bin/openssl /opt/local/bin/openssl}"
find_openssl() {
    [ -n "$OPENSSL" ] && return 0
    for cand in openssl $OPENSSL_PLACES; do
        if have "$cand" && "$cand" pkeyutl -help 2>&1 | grep -q -- '-rawin'; then OPENSSL="$cand"; return 0; fi
    done
    return 1
}
can_check_signature() { find_openssl; }

# verify_signature <envelope> <signature file> -> 0 checked and good, 1 checked and bad, 2 cannot check
verify_signature() {
    can_check_signature || return 2
    keys="${AGENTMUX_INSTALL_TEST_KEYS:-$UPDATE_KEYS}"
    for entry in $keys; do
        id="${entry%%:*}"
        b64="${entry#*:}"
        line="$(grep "^$id " "$2" | head -n 1 || true)"
        [ -n "$line" ] || continue
        printf '%s' "${line#* }" | "$OPENSSL" base64 -d -A > "$TMP/sig.bin" 2> /dev/null || continue
        # The 12 bytes that turn 32 raw Ed25519 key bytes into a DER public key.
        { printf '\060\052\060\005\006\003\053\145\160\003\041\000'; printf '%s' "$b64" | "$OPENSSL" base64 -d -A; } > "$TMP/key.der" 2> /dev/null || continue
        "$OPENSSL" pkey -pubin -inform DER -in "$TMP/key.der" -out "$TMP/key.pem" 2> /dev/null || continue
        if "$OPENSSL" pkeyutl -verify -pubin -inkey "$TMP/key.pem" -rawin -in "$1" -sigfile "$TMP/sig.bin" > /dev/null 2>&1; then return 0; fi
        return 1
    done
    return 1
}

# Is `$1` (x.y.z, maybe with a suffix) at or above `$2` (x.y.z)? A suffix on the last part is ignored, so 0.60.31-rc1 compares
# as 0.60.31: at the floor, never below it (a pre-release of the floor's version must carry the signature too).
version_at_least() {
    va="$1"; vb="$2"
    for part in 1 2 3; do
        na="${va%%.*}"; na="${na%%[!0-9]*}"; nb="${vb%%.*}"; nb="${nb%%[!0-9]*}"
        [ "${na:-0}" -eq "${nb:-0}" ] || { [ "${na:-0}" -gt "${nb:-0}" ]; return; }
        case "$va" in *.*) va="${va#*.}" ;; *) va=0 ;; esac
        case "$vb" in *.*) vb="${vb#*.}" ;; *) vb=0 ;; esac
    done
    return 0
}

# Base64 with whatever is here: openssl (LibreSSL does this) or base64.
b64_decode() { if have openssl; then openssl base64 -d -A; else base64 -d; fi; }
b64_encode() { if have openssl; then openssl base64 -A; else base64 | tr -d '\n'; fi; }

# True when this system's ssh-keygen can check an SSH signature (`-Y verify`, OpenSSH 8.0 and later).
can_check_sshsig() {
    have ssh-keygen || return 1
    ck_out="$(ssh-keygen -Y verify 2>&1 < /dev/null || true)"
    case "$ck_out" in *"illegal option"* | *"invalid option"* | *"unknown option"* | *"unsupported option"*) return 1 ;; esac
    return 0
}

# verify_sshsig <envelope> <release base> -> 0 checked and good, 1 checked and bad, 2 cannot check (no ssh-keygen -Y, or a release
# from before the floor). From the floor on, a missing or unreadable .sshsig is a failure (die), not a fallback: a release that
# could have been checked this way and has no signature is not installed. The signer is only ever one of the pinned keys, put
# in an allowed-signers file here; the key carried inside the signature is checked against them by ssh-keygen, never trusted.
verify_sshsig() {
    SSH_WHY=""
    can_check_sshsig || { SSH_WHY=tool; return 2; }
    version_at_least "$VERSION" "${AGENTMUX_INSTALL_SSHSIG_FLOOR:-$SSHSIG_FLOOR}" || { SSH_WHY=floor; return 2; }
    if ! ( fetch "$2/AgentMux-$VERSION-envelope.json.sshsig" "$TMP/envelope.sshsig" ) > /dev/null 2>&1; then
        die "this release ($VERSION) should carry AgentMux-$VERSION-envelope.json.sshsig (every release from $SSHSIG_FLOOR on does) and it could not be downloaded: not installing"
    fi
    : > "$TMP/allowed_signers"
    keys="${AGENTMUX_INSTALL_TEST_KEYS:-$UPDATE_KEYS}"
    for entry in $keys; do
        b64="${entry#*:}"
        # The key as an SSH key blob: the string "ssh-ed25519" (4-byte length 11), then the 32 raw bytes (length 32).
        blob="$({ printf '\000\000\000\013ssh-ed25519\000\000\000\040'; printf '%s' "$b64" | b64_decode; } | b64_encode)" || return 1
        printf '%s namespaces="%s" ssh-ed25519 %s\n' "$SSHSIG_NAMESPACE" "$SSHSIG_NAMESPACE" "$blob" >> "$TMP/allowed_signers"
    done
    if ssh-keygen -Y verify -f "$TMP/allowed_signers" -I "$SSHSIG_NAMESPACE" -n "$SSHSIG_NAMESPACE" -s "$TMP/envelope.sshsig" < "$1" > "$TMP/sshsig.out" 2>&1; then return 0; fi
    return 1
}

# Pull `"key":"value"` or `"key":number` out of a JSON text with no spaces or newlines in it.
json_field() { printf '%s' "$1" | sed -n 's/.*"'"$2"'":"\{0,1\}\([^",}]*\)"\{0,1\}.*/\1/p' | head -n 1; }

# download_verified <file name> <destination>: download a release file and check it against the signed manifest.
download_verified() {
    dv_name="$1"
    dv_dest="$2"
    mktmp
    dv_base="${AGENTMUX_INSTALL_RELEASE_BASE:-$RELEASES/download/v$VERSION}"
    fetch "$dv_base/AgentMux-$VERSION-manifest.json" "$TMP/manifest.json"
    fetch "$dv_base/AgentMux-$VERSION-envelope.json" "$TMP/envelope.json"
    fetch "$dv_base/AgentMux-$VERSION-envelope.json.sig" "$TMP/envelope.sig"

    dv_sig=0
    verify_signature "$TMP/envelope.json" "$TMP/envelope.sig" || dv_sig=$?
    dv_how=""
    if [ "$dv_sig" = 0 ]; then
        dv_how="Ed25519, with $("$OPENSSL" version 2> /dev/null | head -n 1)"
    elif [ "$dv_sig" = 2 ]; then
        # Not with openssl: the SSH signature of the same envelope, with the system's ssh-keygen, when it can.
        dv_sig=0
        verify_sshsig "$TMP/envelope.json" "$dv_base" || dv_sig=$?
        if [ "$dv_sig" = 0 ]; then
            dv_tool="ssh-keygen"
            if have ssh; then dv_v="$(ssh -V 2>&1 | head -n 1 | sed 's/,.*//')"; case "$dv_v" in OpenSSH*) dv_tool="$dv_v" ;; esac; fi
            dv_how="Ed25519 (SSH signature), with $dv_tool"
        fi
    fi
    case "$dv_sig" in
        0) say "signature of the release checked: $dv_how" ;;
        1) die "the release's signature does not match: not installing$([ -s "$TMP/sshsig.out" ] && printf ' (ssh-keygen says: %s)' "$(head -n 1 "$TMP/sshsig.out")")" ;;
        *)
            dv_ossl="$(openssl version 2> /dev/null | head -n 1 || true)"
            [ -n "$dv_ossl" ] || dv_ossl="no openssl"
            # Why the SSH signature was not used either: this release is older than the first that has one, or there is no usable ssh-keygen.
            case "${SSH_WHY:-tool}" in
                floor) dv_why="this release ($VERSION) is older than ${AGENTMUX_INSTALL_SSHSIG_FLOOR:-$SSHSIG_FLOOR}, the first with an SSH signature" ;;
                *) dv_why="there is no ssh-keygen of OpenSSH 8.0 or newer to check the SSH signature that releases from $SSHSIG_FLOOR on carry" ;;
            esac
            [ "$STALE_LATEST" = 0 ] || die "$(stale_latest_message)"
            [ "$REQUIRE_SIGNATURE" = 0 ] || die "the release's signature cannot be checked here ($dv_ossl cannot, and $dv_why) and --require-signature was given"
            say "signature NOT checked: this system's openssl ($dv_ossl) cannot check Ed25519 signatures (it needs OpenSSL 3; on a Mac, Homebrew's openssl@3 does, if you have it), and $dv_why"
            say "what is checked instead: the file's size and SHA-256 against the manifest. That catches a damaged download, not a release that was replaced upstream"
            ;;
    esac

    dv_env="$(tr -d ' \n\r\t' < "$TMP/envelope.json")"
    [ "$(json_field "$dv_env" tag)" = "v$VERSION" ] || die "the envelope is for another release"
    dv_want_manifest="$(json_field "$dv_env" manifest_sha256)"
    [ -n "$dv_want_manifest" ] && [ "$(sha256_of "$TMP/manifest.json")" = "$dv_want_manifest" ] || die "the manifest is not the one the envelope names"

    dv_man="$(tr -d ' \n\r\t' < "$TMP/manifest.json")"
    dv_entry="$(printf '%s' "$dv_man" | grep -o '{"name":"'"$(printf '%s' "$dv_name" | sed 's/\./\\./g')"'","size":[0-9]*,"sha256":"[0-9a-f]*"}' | head -n 1 || true)"
    if [ -z "$dv_entry" ]; then
        case "$dv_name" in agentmux-headless-* | agentmux-server-*) die "this release has no AgentMux Headless package for this system (the signed manifest does not list $dv_name)" ;; esac
        die "the signed manifest does not list $dv_name"
    fi
    dv_want_size="$(json_field "$dv_entry" size)"
    dv_want_sha="$(json_field "$dv_entry" sha256)"

    printf '+ download %s\n' "$dv_name"
    fetch "$dv_base/$dv_name" "$dv_dest"
    dv_got_size="$(wc -c < "$dv_dest" | tr -d ' ')"
    [ "$dv_got_size" = "$dv_want_size" ] || { rm -f "$dv_dest"; die "$dv_name is $dv_got_size bytes, the manifest says $dv_want_size"; }
    [ "$(sha256_of "$dv_dest")" = "$dv_want_sha" ] || { rm -f "$dv_dest"; die "$dv_name does not match the manifest's SHA-256"; }
    if [ "$dv_sig" = 0 ]; then say "$dv_name matches the signed manifest"; else say "$dv_name matches the manifest's size and SHA-256 (the manifest's signature was not checked)"; fi
}

# ---- the PATH ----
# A fresh ~/.local/bin is not on the PATH of the shell this ran from, and a login shell only adds it when the folder
# exists. The startup file that fixes it is the one the person's own shell reads: macOS's zsh never reads ~/.profile.
PATH_BEGIN="# >>> agentmux PATH >>>"
PATH_END="# <<< agentmux PATH <<<"

# The startup files to put the PATH line in, one per line, for the shell in $SHELL (the login shell: what a new terminal runs).
path_files() {
    shell_name="$(basename "${SHELL:-}")"
    if [ -z "$shell_name" ] && [ "$OS" = macos ]; then shell_name=zsh; fi
    case "$shell_name" in
        zsh) printf '%s
' "${ZDOTDIR:-$HOME}/.zprofile" "${ZDOTDIR:-$HOME}/.zshrc" ;; # a login shell, and the interactive one a terminal tab or an editor opens; zsh reads them from $ZDOTDIR when it is set
        bash)
            # A bash login shell reads the first of these that exists; a new file ahead of an existing one would stop that one
            # from loading, so the first that exists is the one used. With none, macOS's Terminal (login shells) gets ~/.bash_profile.
            if [ -f "$HOME/.bash_profile" ]; then printf '%s
' "$HOME/.bash_profile"
            elif [ -f "$HOME/.bash_login" ]; then printf '%s
' "$HOME/.bash_login"
            elif [ -f "$HOME/.profile" ]; then printf '%s
' "$HOME/.profile"
            elif [ "$OS" = macos ]; then printf '%s
' "$HOME/.bash_profile"
            else printf '%s
' "$HOME/.profile"; fi
            if [ -f "$HOME/.bashrc" ]; then printf '%s
' "$HOME/.bashrc"; fi
            ;;
        fish) printf '%s
' "${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/agentmux.fish" ;; # fish reads conf.d from $XDG_CONFIG_HOME when it is set
        *) printf '%s
' "$HOME/.profile" ;;
    esac
}

# Append the marked PATH block to <file>. 0: added. 1: it is there already (nothing changed). 2: could not write.
add_path_block() { # <file>
    pb_file="$1"
    if [ -f "$pb_file" ] && grep -qF "$PATH_BEGIN" "$pb_file"; then return 1; fi
    mkdir -p "$(dirname "$pb_file")" 2> /dev/null || return 2
    {
        if [ -s "$pb_file" ]; then printf '
'; fi
        printf '%s
' "$PATH_BEGIN"
        case "$pb_file" in
            *.fish) printf '%s
' 'if not contains -- "$HOME/.local/bin" $PATH' '    set -gx PATH "$HOME/.local/bin" $PATH' 'end' ;;
            *) printf '%s
' 'case ":$PATH:" in' '    *":$HOME/.local/bin:"*) ;;' '    *) export PATH="$HOME/.local/bin:$PATH" ;;' 'esac' ;;
        esac
        printf '%s
' "$PATH_END"
    } >> "$pb_file" 2> /dev/null || return 2
}

# After an install into ~/.local/bin: where the program is, and (unless --no-modify-path) the PATH line put in the
# startup file of the person's shell, with exactly which file changed and how to use the program now.
path_hint() { # <command name>
    case ":$PATH:" in
        *":$HOME/.local/bin:"*) return ;;
    esac
    say "$1 is at $HOME/.local/bin/$1, which is not on your PATH yet"
    say "run it now with the full path:  $HOME/.local/bin/$1"
    changed=""
    failed=""
    if [ "$MODIFY_PATH" = 1 ]; then
        NL="$(printf '
.')"; NL="${NL%.}"
        old_ifs="$IFS"; IFS="$NL"
        for f in $(path_files); do
            IFS="$old_ifs"
            rc=0; add_path_block "$f" || rc=$?
            case "$rc" in 0) changed="${changed:+$changed and }$f" ;; 2) failed="${failed:+$failed, }$f" ;; esac
            IFS="$NL"
        done
        IFS="$old_ifs"
    fi
    if [ -n "$changed" ]; then
        say "added ~/.local/bin to your PATH in $changed (the lines between \"$PATH_BEGIN\" and \"$PATH_END\"; delete them to undo)"
        say "a new terminal has it. In this one, use it now with:  export PATH=\"\$HOME/.local/bin:\$PATH\""
    elif [ "$MODIFY_PATH" = 1 ] && [ -z "$failed" ]; then
        say "your shell's startup file already has the lines that add it: open a new terminal, or in this one run:  export PATH=\"\$HOME/.local/bin:\$PATH\""
    else
        if [ -n "$failed" ]; then say "could not write to $failed"; fi
        say "to add it to the PATH of this shell:  export PATH=\"\$HOME/.local/bin:\$PATH\"  (put that line in your shell's startup file to keep it)"
    fi
}

# ---- Linux ----
linux_pm() {
    if [ -n "${AGENTMUX_INSTALL_PM:-}" ]; then
        if [ "$AGENTMUX_INSTALL_PM" != none ]; then echo "$AGENTMUX_INSTALL_PM"; fi # "none" is for the tests
        return
    fi
    if have apt-get; then echo apt
    elif have dnf; then echo dnf
    elif have zypper; then echo zypper
    fi
}

install_linux_repo() {
    pm="$1"
    say "adding the signed AgentMux repository and installing with $pm (this needs root)"
    need_root_tool
    case "$pm" in
        apt)
            fetch_to_system "$PKG_HOST/agentmux-archive-keyring.gpg" /usr/share/keyrings/agentmux-archive-keyring.gpg
            fetch_to_system "$PKG_HOST/agentmux.sources" /etc/apt/sources.list.d/agentmux.sources
            run $SUDO apt-get update
            run $SUDO apt-get install -y agentmux
            ;;
        dnf)
            fetch_to_system "$PKG_HOST/agentmux.repo" /etc/yum.repos.d/agentmux.repo
            run $SUDO dnf install -y agentmux
            ;;
        zypper)
            if [ "$DRY_RUN" = 1 ] || ! $SUDO zypper lr agentmux > /dev/null 2>&1; then
                run $SUDO zypper --non-interactive addrepo --refresh "$PKG_HOST/agentmux.repo"
            fi
            run $SUDO zypper --non-interactive --gpg-auto-import-keys refresh
            run $SUDO zypper --non-interactive install -y agentmux
            ;;
        *) die "unknown package manager: $pm" ;;
    esac
}

# Run a new program once before it replaces what works: on an older system the loader refuses it ("GLIBC_2.34 not
# found"). Any other answer counts as started; a release without the flag answers with a usage error.
must_start() { # <program> <folder to remove when it cannot start>
    rc=0
    said="$("$1" --version < /dev/null 2>&1)" || rc=$?
    case "$said" in *GLIBC_*"not found"* | *"error while loading shared libraries"*) rc=127 ;; esac
    [ "$rc" -ge 126 ] || return 0
    rm -rf "$2"
    die "$(basename "$1") $VERSION cannot start on this system, so nothing was changed: $(printf '%s\n' "$said" | head -n 1)"
}

install_linux_portable() {
    have tar || die "tar is needed"
    resolve_version
    name="AgentMux_${VERSION}_amd64-portable.tar.xz"
    dest="$HOME/.local/share/agentmux"
    say "no package manager found (or --method download): installing the portable copy of $VERSION into $dest"
    if [ "$DRY_RUN" = 1 ]; then
        printf '+ download %s and check it against the signed manifest\n' "$name"
        printf '+ tar -xJf %s -C %s\n' "$name" "$dest"
        printf '+ check that the new program starts on this system, before the old copy goes\n'
        printf '+ ln -sf %s/AgentMux/agentmux.sh %s/.local/bin/agentmux\n' "$dest" "$HOME"
        printf '+ add AgentMux to the app launcher (~/.local/share/applications and icons)\n'
        return
    fi
    mktmp
    download_verified "$name" "$TMP/$name"
    new="$dest/.unpack"
    rm -rf "$new"
    mkdir -p "$new" "$HOME/.local/bin"
    tar -xJf "$TMP/$name" -C "$new" || { rm -rf "$new"; die "could not unpack $name (is xz installed?)"; }
    [ -x "$new/AgentMux/agentmux.sh" ] || { rm -rf "$new"; die "the tarball has no AgentMux/agentmux.sh"; }
    for program in "$new"/AgentMux/usr/bin/agentmux-srv-*; do
        if [ -x "$program" ]; then must_start "$program" "$new"; fi
    done
    rm -rf "$dest/AgentMux"
    mv "$new/AgentMux" "$dest/AgentMux"
    rm -rf "$new"
    ln -sf "$dest/AgentMux/agentmux.sh" "$HOME/.local/bin/agentmux"
    register_linux_desktop_entry "$dest/AgentMux"
    say "to remove it later (it keeps your data unless you add --purge):  agentmux --uninstall"
    path_hint agentmux
}

# Put AgentMux in the desktop's app launcher (an app-menu entry and the icons, in ~/.local/share), so it is listed there
# and not only started by the `agentmux` command. The tarball carries the writer; a tarball from before it did has none,
# and agentmux.sh does the same on its first start. A failure only means no entry.
register_linux_desktop_entry() {
    root="$1"
    [ -x "$root/install-linux-desktop.sh" ] || return 0
    ver="$(cat "$root/usr/share/agentmux/VERSION" 2> /dev/null || true)"
    [ -n "$ver" ] || return 0
    chan="$(cat "$root/usr/share/agentmux/CHANNEL" 2> /dev/null || echo stable)"
    if AGENTMUX_REGISTER_LINKS=1 AGENTMUX_PRUNE_OLD_ENTRIES=1 bash "$root/install-linux-desktop.sh" "$HOME/.local/bin/agentmux" "agentmux-$chan-$ver" > /dev/null 2>&1; then
        say "added AgentMux to your app launcher"
    fi
}

launch_linux() {
    [ "$NO_LAUNCH" = 0 ] && [ "$DRY_RUN" = 0 ] || return 0
    if [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then say "installed. No display here: run  agentmux  from a desktop session."; return 0; fi
    agentmux_bin="$(command -v agentmux || echo "$HOME/.local/bin/agentmux")"
    say "starting AgentMux"
    nohup "$agentmux_bin" > /dev/null 2>&1 < /dev/null &
}

# ---- macOS ----
tap_exists() {
    have curl && curl -fsI --proto '=https' -o /dev/null "$TAP_CASK_URL" 2> /dev/null
}

install_macos_brew() {
    run brew install --cask agentmuxai/tap/agentmux
}

install_macos_dmg() {
    resolve_version
    name="AgentMux_${VERSION}_arm64.dmg"
    if [ -w /Applications ]; then target=/Applications; else target="$HOME/Applications"; fi
    say "installing $VERSION from the .dmg into $target"
    if [ "$DRY_RUN" = 1 ]; then
        printf '+ download %s and check it against the signed manifest\n' "$name"
        printf '+ hdiutil attach, copy AgentMux.app to %s, hdiutil detach\n' "$target"
        return
    fi
    have hdiutil || die "hdiutil is needed"
    mktmp
    download_verified "$name" "$TMP/$name"
    mkdir -p "$target" "$TMP/mnt"
    hdiutil attach -nobrowse -readonly -mountpoint "$TMP/mnt" "$TMP/$name" > /dev/null || die "could not open the .dmg"
    rm -rf "$target/AgentMux.app"
    if ! ditto "$TMP/mnt/AgentMux.app" "$target/AgentMux.app"; then hdiutil detach "$TMP/mnt" > /dev/null 2>&1 || true; die "could not copy AgentMux.app to $target"; fi
    hdiutil detach "$TMP/mnt" > /dev/null || true
}

launch_macos() {
    [ "$NO_LAUNCH" = 0 ] && [ "$DRY_RUN" = 0 ] || return 0
    say "starting AgentMux"
    open -a AgentMux 2> /dev/null || open "/Applications/AgentMux.app" 2> /dev/null || open "$HOME/Applications/AgentMux.app" || true
}

# ---- AgentMux Headless ----
# Where an install from before the rename put its program (its `current` link's program): a link to it is this install's own.
OLD_TARGET="$HOME/.agentmux/server/current/bin/agentmux"

# Is the name `agentmux` free for Headless's program? The desktop app's launcher has that name, and is not replaced.
agentmux_name_is_free() { # <the program the link points at>
    link="$HOME/.local/bin/agentmux"
    # Whatever is at the link's path that is not this install's own link (the desktop's launcher, say) is not replaced.
    if [ -e "$link" ] || [ -L "$link" ]; then
        here="$(readlink "$link" 2> /dev/null || true)"
        [ "$here" = "$1" ] || [ "$here" = "$OLD_TARGET" ] || return 1
    fi
    found="$(command -v agentmux 2> /dev/null || true)"
    if [ -z "$found" ] || [ "$found" = "$link" ]; then return 0; fi
    there="$(readlink "$found" 2> /dev/null || true)"
    [ "$there" = "$1" ] || [ "$there" = "$OLD_TARGET" ]
}

install_server() {
    have tar || die "tar is needed"
    resolve_version
    case "$ARCH" in x86_64) sarch=x64 ;; *) sarch="$ARCH" ;; esac
    sname="agentmux-headless-${VERSION}-${OS}-${sarch}"
    base="$HOME/.agentmux/headless"
    dest="$base/$VERSION"
    target="$base/current/bin/agentmux"
    say "installing AgentMux Headless $VERSION into $dest"
    if [ "$DRY_RUN" = 1 ]; then
        printf '+ download %s.tar.gz and check it against the signed manifest\n' "$sname"
        printf '+ tar -xzf %s.tar.gz into %s\n' "$sname" "$dest"
        printf '+ ln -sfn %s %s/current\n' "$dest" "$base"
        printf '+ ln -sf %s %s/.local/bin/agentmux-headless\n' "$target" "$HOME"
        if agentmux_name_is_free "$target"; then printf '+ ln -sf %s %s/.local/bin/agentmux\n' "$target" "$HOME"; fi
        if [ -d "$HOME/.agentmux/server/current" ]; then printf '+ say that the install in %s/.agentmux/server is no longer used\n' "$HOME"; fi
        if [ "$SETUP" = 1 ]; then printf '+ agentmux-headless setup --yes --no-open --service\n'; fi
        return
    fi
    mktmp
    download_verified "$sname.tar.gz" "$TMP/$sname.tar.gz"
    mkdir -p "$base" "$HOME/.local/bin"
    rm -rf "$dest.new"
    mkdir -p "$dest.new"
    tar -xzf "$TMP/$sname.tar.gz" -C "$dest.new" --strip-components=1 || { rm -rf "$dest.new"; die "could not unpack $sname.tar.gz"; }
    if [ ! -x "$dest.new/bin/agentmux" ] || [ ! -x "$dest.new/bin/agentmux-srv" ] || [ ! -f "$dest.new/web/index.html" ]; then
        rm -rf "$dest.new"
        die "$sname.tar.gz is not an AgentMux Headless package (no bin/agentmux, bin/agentmux-srv or web/index.html)"
    fi
    must_start "$dest.new/bin/agentmux" "$dest.new"
    must_start "$dest.new/bin/agentmux-srv" "$dest.new"
    # The program of the version being replaced keeps running from its own folder until it is restarted.
    rm -rf "$dest"
    mv "$dest.new" "$dest"
    ln -sfn "$dest" "$base/current"
    # `agentmux-headless` is always this program's name on the PATH; `agentmux` too when nothing else has it.
    cmd=agentmux-headless
    ln -sf "$target" "$HOME/.local/bin/agentmux-headless"
    if agentmux_name_is_free "$target"; then
        ln -sf "$target" "$HOME/.local/bin/agentmux"
        cmd=agentmux
    else
        say "something else is already named agentmux here (the desktop app?): run this one as  agentmux-headless"
    fi
    # An install from before the rename lives in ~/.agentmux/server: its link name goes, its folder is named so it can be removed.
    if [ "$(readlink "$HOME/.local/bin/agentmux-server" 2> /dev/null || true)" = "$OLD_TARGET" ]; then rm -f "$HOME/.local/bin/agentmux-server"; fi
    if [ -d "$HOME/.agentmux/server/current" ]; then
        say "the install in ~/.agentmux/server (from before the rename) is no longer used: stop its server, then remove it with  rm -rf ~/.agentmux/server"
        say "a login service made by that install still points there: run  $cmd setup --service  to point it at this one"
    fi
    path_hint "$cmd"
    if [ "$SETUP" = 1 ]; then
        "$HOME/.local/bin/$cmd" setup --yes --no-open --service || die "setup did not finish: run  $cmd doctor  to see why"
    else
        say "next: run  $cmd setup  to choose a port, start AgentMux Headless and open it in your browser"
    fi
}

# ---- go ----
# Everything above only defines functions; nothing is installed until main runs at the very end,
# so a download cut short (curl | sh) does nothing.
main() {
    if [ "$DRY_RUN" = 1 ]; then mode=", dry run"; else mode=""; fi
    say "agentmux-install $SCRIPT_VERSION: $OS $ARCH$mode"

    if [ "$SERVER" = 1 ]; then
        install_server
        say "done"
        return
    fi

    if [ "$OS" = linux ]; then
        PM="$(linux_pm || true)"
        if [ "$METHOD" != download ] && [ -n "$PM" ]; then
            if [ -n "$VERSION" ]; then say "note: --version is not used with the package repository: it installs the newest version it has. Use --method download for $VERSION."; fi
            install_linux_repo "$PM"
        else
            [ "$METHOD" != package-manager ] || die "no supported package manager (apt, dnf or zypper) found"
            install_linux_portable
        fi
        launch_linux
    else
        if [ "$METHOD" != download ] && have brew && tap_exists; then
            install_macos_brew
        else
            [ "$METHOD" != package-manager ] || die "Homebrew or its AgentMux cask is not available"
            install_macos_dmg
        fi
        launch_macos
    fi
    say "done"
}

main
