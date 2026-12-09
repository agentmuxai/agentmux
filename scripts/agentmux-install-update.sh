#!/bin/sh
# agentmux-install-update <file> <version> <launcher pid>
# agentmux-install-update --go-back <version> <launcher pid>
#
# Installs an AgentMux .deb, .rpm or Arch package that AgentMux downloaded for its own upgrade.
# Shipped by all three packages as /opt/agentmux/bin/agentmux-install-update and run as
# root through pkexec (polkit action ai.agentmux.install-update), so the desktop
# asks for the user's password. See docs/specs/SPEC_LINUX_PACKAGE_UPGRADE_AND_REPOSITORY_2026_10_24.md §3.2.
#
# It trusts nothing it is given except as a request. Every argument comes from a
# process running as the user:
#   - the file is copied (not followed through a symlink) into a root-only
#     directory and only the copy is used, so it can't change after it is checked;
#   - the file is checked against the release's signed manifest, fetched here from the
#     release's own address and verified by this install's launcher with the key it
#     pins, never against anything the caller names, so a hash of one's own can't get a
#     file of one's own installed as root (a release from before signing, which has no
#     manifest, is checked against the checksum GitHub lists for it);
#   - the package must be `agentmux`, exactly <version>, for this architecture, and
#     newer than the installed one;
#   - an Arch package is installed only with the signature AgentMux's pacman repository
#     made for it, checked against the key this computer's pacman trusts (never with the
#     signature check off): the release asset itself is unsigned, so the signature is
#     fetched from the repository (HTTPS) and the file is the one the signed manifest
#     lists, which is the one the repository holds;
#   - nothing may run from /opt/agentmux (any user's AgentMux) once the launcher has
#     quit, since replacing libcef.so under a running CEF can crash it.
#
# --go-back installs the version the last upgrade replaced (the record
# /var/lib/agentmux/last-upgrade, written by this script), once, and only while the
# version that upgrade installed is still the installed one. There is no file from the
# user then: the script downloads the release's package itself, from GitHub over
# HTTPS, and checks it against the signed manifest the same way.
#
# On stdout it prints READY once everything is checked and it is waiting for the
# launcher to quit; the launcher reads that to know the password was accepted and
# the file is good. Failures are one line on stderr and a non-zero status.
set -u
umask 077
PATH=/usr/sbin:/usr/bin:/sbin:/bin
# A test run directly puts its fake package tools first; under pkexec neither
# variable exists.
[ -n "${AGENTMUX_HELPER_TEST:-}" ] && PATH="${AGENTMUX_HELPER_PATH:-}:$PATH"
export PATH
LC_ALL=C
export LC_ALL

REPO_API="${AGENTMUX_UPDATE_API:-https://api.github.com/repos/agentmuxai/agentmux/releases/tags}"
INSTALL_ROOT="${AGENTMUX_INSTALL_ROOT:-/opt/agentmux}"
CACHE_DIR="${AGENTMUX_CACHE_DIR:-/var/cache/agentmux}"
STATE_DIR="${AGENTMUX_STATE_DIR:-/var/lib/agentmux}"
PROC_DIR="${AGENTMUX_PROC_DIR:-/proc}"
QUIT_WAIT="${AGENTMUX_QUIT_WAIT:-120}"
DOWNLOAD_BASE="${AGENTMUX_DOWNLOAD_BASE:-https://github.com/agentmuxai/agentmux/releases/download}"
PACKAGES_BASE="${AGENTMUX_PACKAGES_BASE:-https://packages.agentmux.ai}"
PACMAN_CONF="${AGENTMUX_PACMAN_CONF:-/etc/pacman.conf}"

die() {
    echo "agentmux-install-update: $*" >&2
    exit 1
}

# Under pkexec the environment is reset, so the variables above are only ever set
# by a test run directly.
if [ -z "${AGENTMUX_HELPER_TEST:-}" ] && [ "$(id -u)" != 0 ]; then
    die "must run as root (through pkexec)"
fi
GO_BACK=0
if [ "${1:-}" = "--go-back" ]; then
    GO_BACK=1
    shift
    [ "$#" -eq 2 ] || die "usage: agentmux-install-update --go-back <version> <launcher pid>"
    FILE=
    VERSION=$1
    LAUNCHER_PID=$2
else
    [ "$#" -eq 3 ] || die "usage: agentmux-install-update <file> <version> <launcher pid>"
    FILE=$1
    VERSION=$2
    LAUNCHER_PID=$3
fi

case "$VERSION" in
'' | *[!0-9A-Za-z.+~-]*) die "not a version: $VERSION" ;;
esac
case "$LAUNCHER_PID" in
'' | *[!0-9]*) die "not a process id: $LAUNCHER_PID" ;;
esac

# --- which package manager owns this install ---
LAUNCHER="$INSTALL_ROOT/bin/agentmux-launcher"
if dpkg-query -S "$LAUNCHER" >/dev/null 2>&1; then
    OWNER=deb
elif rpm -qf "$LAUNCHER" >/dev/null 2>&1; then
    OWNER=rpm
elif [ "$(pacman -Qoq "$LAUNCHER" 2>/dev/null)" = agentmux ]; then
    # The package named agentmux: an install from agentmux-bin or any other name is not this one.
    OWNER=pacman
else
    die "AgentMux isn't installed by dpkg, rpm or pacman"
fi

# The installed version, from the package database of the manager that owns the install (never from the caller).
installed_version() {
    case "$OWNER" in
    deb) dpkg-query -W -f='${Version}' agentmux 2>/dev/null ;;
    rpm) rpm -q --queryformat '%{VERSION}' agentmux 2>/dev/null ;;
    pacman) pacman -Q agentmux 2>/dev/null | awk '{ sub(/-[^-]*$/, "", $2); print $2 }' ;;
    esac
}

# --- the file: a regular file of the invoking user, copied into a directory only
# root can enter, without following a symlink; or, going back, none ---
mkdir -p "$CACHE_DIR" || die "can't create $CACHE_DIR"
chmod 700 "$CACHE_DIR" || die "can't secure $CACHE_DIR"
WORK=$(mktemp -d "$CACHE_DIR/install.XXXXXX") || die "can't make a work folder"
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT

# fetch <url> [seconds] [follow]: the page, over HTTPS only. `follow` is for the release
# download, which GitHub answers with a redirect to its asset storage (the listing is
# not redirected); a redirect may only go to another HTTPS address.
fetch() {
    if command -v curl >/dev/null 2>&1; then
        if [ "${3:-}" = follow ]; then
            curl -fsS -L --proto '=https' --proto-redir '=https' --tlsv1.2 --max-time "${2:-30}" "$1"
        else
            curl -fsS --proto '=https' --tlsv1.2 --max-time "${2:-30}" "$1"
        fi
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O - --https-only --secure-protocol=TLSv1_2 --timeout="${2:-30}" "$1"
    else
        return 127
    fi
}

if [ "$GO_BACK" = 1 ]; then
    # Only to the version the last upgrade replaced, and only while the version it
    # installed is still the installed one.
    RECORD_FROM=$(sed -n 's/^from=//p' "$STATE_DIR/last-upgrade" 2>/dev/null | head -n 1)
    RECORD_TO=$(sed -n 's/^to=//p' "$STATE_DIR/last-upgrade" 2>/dev/null | head -n 1)
    [ -n "$RECORD_FROM" ] && [ -n "$RECORD_TO" ] || die "there is no upgrade to go back from"
    [ "$VERSION" = "$RECORD_FROM" ] || die "the last upgrade replaced $RECORD_FROM, not $VERSION"
    NOW=$(installed_version)
    [ "$NOW" = "$RECORD_TO" ] || die "AgentMux $NOW is installed, not $RECORD_TO, so there is nothing to go back from"
    case "$OWNER" in
    deb) NAME="AgentMux_${VERSION}_amd64.deb" ;;
    rpm) NAME="AgentMux-${VERSION}-1.x86_64.rpm" ;;
    pacman) NAME="agentmux-${VERSION}-1-x86_64.pkg.tar.zst" ;;
    esac
    KIND=$OWNER
    COPY="$WORK/$NAME"
    fetch "$DOWNLOAD_BASE/v$VERSION/$NAME" 900 follow >"$COPY" || die "can't download AgentMux $VERSION to go back to it"
    chmod 600 "$COPY"
else
    case "$FILE" in
    /*) ;;
    *) die "the file must be an absolute path" ;;
    esac
    [ ! -L "$FILE" ] || die "$FILE is a symlink"
    [ -f "$FILE" ] || die "$FILE isn't a file"
    if [ -n "${PKEXEC_UID:-}" ]; then
        [ "$(stat -c %u -- "$FILE" 2>/dev/null)" = "$PKEXEC_UID" ] || die "$FILE isn't the invoking user's file"
    fi
    NAME=$(basename -- "$FILE")
    case "$NAME" in
    "AgentMux_${VERSION}_amd64.deb") KIND=deb ;;
    "AgentMux-${VERSION}-1.x86_64.rpm") KIND=rpm ;;
    "agentmux-${VERSION}-1-x86_64.pkg.tar.zst") KIND=pacman ;;
    *) die "$NAME isn't the AgentMux $VERSION package" ;;
    esac
    COPY="$WORK/$NAME"
    dd if="$FILE" of="$COPY" iflag=nofollow bs=1M status=none 2>/dev/null || die "can't read $FILE"
    chmod 600 "$COPY"
fi

# --- the signed manifest ---
# The release's envelope, its signature and its manifest come from the release's own
# address (never from the caller), over HTTPS. The launcher of this install checks them
# against the key it pins and the file against the manifest: the same decision the app
# makes before it downloads (docs/specs/SPEC_SIGNED_UPDATE_CHECKSUMS_2026_10_25.md), so
# this script holds neither the key nor the rules.
SIGNED_DIR="$WORK/signed"
mkdir "$SIGNED_DIR" || die "can't make a work folder"
UNREACHABLE=
# get_release_file <name>: into $SIGNED_DIR. A release without the file (HTTP 404) leaves
# it out; any other failure is "unreachable" (the launcher refuses, never falls back).
get_release_file() {
    code=
    if command -v curl >/dev/null 2>&1; then
        code=$(curl -sS -L --proto '=https' --proto-redir '=https' --tlsv1.2 --max-time 30 --max-filesize 1048576 \
            -o "$SIGNED_DIR/$1" -w '%{http_code}' "$DOWNLOAD_BASE/v$VERSION/$1" 2>/dev/null) || code=
    elif command -v wget >/dev/null 2>&1; then
        if wget -q -O "$SIGNED_DIR/$1" --https-only --secure-protocol=TLSv1_2 --timeout=30 "$DOWNLOAD_BASE/v$VERSION/$1" 2>/dev/null; then
            code=200
        elif wget -S -O /dev/null --https-only --timeout=30 "$DOWNLOAD_BASE/v$VERSION/$1" 2>&1 | grep -q 'HTTP/[0-9.]* 404'; then
            code=404
        fi
    fi
    case "$code" in
    200) ;;
    404) rm -f "$SIGNED_DIR/$1" ;;
    *)
        rm -f "$SIGNED_DIR/$1"
        UNREACHABLE="GitHub didn't answer"
        return 1
        ;;
    esac
}
case "$DOWNLOAD_BASE" in
https://github.com/agentmuxai/agentmux/releases/download) ;;
*) { [ -n "${AGENTMUX_HELPER_TEST:-}" ] && [ -z "${AGENTMUX_HELPER_STRICT_BASE:-}" ]; } || die "the release address isn't AgentMux's GitHub releases" ;;
esac
get_release_file "AgentMux-$VERSION-envelope.json" \
    && { [ ! -f "$SIGNED_DIR/AgentMux-$VERSION-envelope.json" ] || { get_release_file "AgentMux-$VERSION-envelope.json.sig" && get_release_file "AgentMux-$VERSION-manifest.json"; }; }
[ -x "$LAUNCHER" ] || die "can't check the signature: $LAUNCHER is missing"
# The release's upgrade floor is held here too, not left to the app having refused first: the launcher takes the floor from the
# manifest it verifies and the version being replaced from this one, which reads it from the package database (never from the
# caller). Going back to an older version is not an upgrade: it has no floor to hold.
INSTALLED_ARG=
if [ "$GO_BACK" != 1 ]; then
    INSTALLED_NOW=$(installed_version)
    [ -n "$INSTALLED_NOW" ] || die "can't tell which AgentMux version is installed"
    INSTALLED_ARG="installed:$INSTALLED_NOW"
fi
# One argument for the reason, quoted, so its words stay together.
if [ -n "$UNREACHABLE" ]; then
    VERIFY_MSG=$(env -i PATH="$PATH" LC_ALL=C "$LAUNCHER" --verify-update "$VERSION" "$SIGNED_DIR" "$COPY" ${INSTALLED_ARG:+"$INSTALLED_ARG"} "unreachable:$UNREACHABLE" 2>&1 >/dev/null)
else
    VERIFY_MSG=$(env -i PATH="$PATH" LC_ALL=C "$LAUNCHER" --verify-update "$VERSION" "$SIGNED_DIR" "$COPY" ${INSTALLED_ARG:+"$INSTALLED_ARG"} 2>&1 >/dev/null)
fi
VERIFY_RC=$?
case "$VERIFY_RC" in
0) ;;
10)
    # A release made before signing existed (before 0.60.4) has no manifest: its file
    # is checked against the checksum GitHub lists for it, as the app does.
    LISTING=$(fetch "$REPO_API/v$VERSION") || die "can't read GitHub's listing of AgentMux $VERSION to check the file (no network, or GitHub is limiting requests); try again later"
    # The release listing is pretty-printed JSON: an asset's "name" line is followed by
    # its "digest" line ("sha256:<hex>").
    EXPECTED=$(printf '%s\n' "$LISTING" | awk -v n="\"name\": \"$NAME\"" '
        index($0, n) { found = 1; next }
        found && /"digest"/ { sub(/.*"sha256:/, ""); sub(/".*/, ""); print; exit }
        found && /"name"/ { exit }')
    case "$EXPECTED" in
    '' | *[!0-9a-f]*) die "GitHub lists no checksum for $NAME" ;;
    esac
    [ "${#EXPECTED}" -eq 64 ] || die "GitHub lists no checksum for $NAME"
    ACTUAL=$(sha256sum <"$COPY" | awk '{print $1}')
    [ "$ACTUAL" = "$EXPECTED" ] || die "$NAME doesn't match the checksum GitHub lists for it"
    ;;
*) die "${VERIFY_MSG:-can't check the signature of AgentMux $VERSION}" ;;
esac

[ "$OWNER" = "$KIND" ] || die "AgentMux was installed by $OWNER, and $NAME is a $KIND package"

# --- the package itself ---
ARCH_NOW=$(uname -m)
if [ "$KIND" = deb ]; then
    PKG_NAME=$(dpkg-deb --field "$COPY" Package 2>/dev/null) || die "$NAME isn't a .deb"
    PKG_VERSION=$(dpkg-deb --field "$COPY" Version 2>/dev/null)
    PKG_ARCH=$(dpkg-deb --field "$COPY" Architecture 2>/dev/null)
    [ "$ARCH_NOW" = x86_64 ] && [ "$PKG_ARCH" = amd64 ] || die "$NAME is for $PKG_ARCH, not this computer"
    INSTALLED=$(dpkg-query -W -f='${Version}' agentmux 2>/dev/null)
elif [ "$KIND" = pacman ]; then
    # An Arch package's own description is its .PKGINFO: `pkgver` is <version>-<release>.
    PKGINFO=$(bsdtar -xOf "$COPY" .PKGINFO 2>/dev/null) || die "$NAME isn't an Arch package"
    pkginfo() { printf '%s\n' "$PKGINFO" | sed -n "s/^$1 = //p" | head -n 1; }
    PKG_NAME=$(pkginfo pkgname)
    PKG_VERSION=$(pkginfo pkgver)
    PKG_VERSION=${PKG_VERSION%-*}
    PKG_ARCH=$(pkginfo arch)
    [ "$ARCH_NOW" = x86_64 ] && [ "$PKG_ARCH" = x86_64 ] || die "$NAME is for $PKG_ARCH, not this computer"
    INSTALLED=$(installed_version)
else
    PKG_NAME=$(rpm -qp --queryformat '%{NAME}' "$COPY" 2>/dev/null) || die "$NAME isn't an .rpm"
    PKG_VERSION=$(rpm -qp --queryformat '%{VERSION}' "$COPY" 2>/dev/null)
    PKG_ARCH=$(rpm -qp --queryformat '%{ARCH}' "$COPY" 2>/dev/null)
    [ "$ARCH_NOW" = x86_64 ] && [ "$PKG_ARCH" = x86_64 ] || die "$NAME is for $PKG_ARCH, not this computer"
    INSTALLED=$(rpm -q --queryformat '%{VERSION}' agentmux 2>/dev/null)
fi
[ "$PKG_NAME" = agentmux ] || die "$NAME is the package '$PKG_NAME', not agentmux"
[ "$PKG_VERSION" = "$VERSION" ] || die "$NAME is version $PKG_VERSION, not $VERSION"
[ -n "$INSTALLED" ] || die "can't tell which AgentMux version is installed"
newer() {
    if [ "$KIND" = deb ]; then
        dpkg --compare-versions "$1" gt "$2"
    elif [ "$KIND" = pacman ]; then
        [ "$(vercmp "$1" "$2")" = 1 ]
    else
        [ "$(rpm --eval "%{lua: print(rpm.vercmp('$1', '$2'))}" 2>/dev/null)" = 1 ]
    fi
}
if [ "$GO_BACK" = 1 ]; then
    newer "$INSTALLED" "$VERSION" || die "$VERSION isn't older than the installed $INSTALLED"
else
    newer "$VERSION" "$INSTALLED" || die "$VERSION isn't newer than the installed $INSTALLED"
fi

# --- an Arch package: the repository's own signature for it, which pacman's keyring must trust ---
# The release asset is unsigned; the repository (packages.agentmux.ai) holds the same file with a detached signature. Checking it here,
# before the person is told all is well, means a computer whose pacman doesn't trust AgentMux's repository key refuses now, and says
# what to do, instead of after AgentMux has quit.
if [ "$KIND" = pacman ]; then
    case "$PACKAGES_BASE" in
    https://packages.agentmux.ai) ;;
    *) { [ -n "${AGENTMUX_HELPER_TEST:-}" ] && [ -z "${AGENTMUX_HELPER_STRICT_BASE:-}" ]; } || die "the package address isn't AgentMux's repository" ;;
    esac
    fetch "$PACKAGES_BASE/arch/x86_64/$NAME.sig" 60 follow >"$COPY.sig" 2>/dev/null || die "can't download the signature of $NAME from AgentMux's repository (no network, or the repository doesn't have it yet); try again later"
    [ -s "$COPY.sig" ] && [ "$(wc -c <"$COPY.sig")" -lt 4096 ] || die "the repository's signature for $NAME isn't one"
    pacman-key --verify "$COPY.sig" >&2 2>&1 \
        || die "pacman can't verify $NAME: its keyring doesn't trust AgentMux's repository key. Add and sign the key as the download page says, or run: sudo pacman -Syu"
fi

# --- everything checked: tell the launcher, then wait for AgentMux to quit ---
echo READY
waited=0
while kill -0 "$LAUNCHER_PID" 2>/dev/null; do
    [ "$waited" -lt "$QUIT_WAIT" ] || die "AgentMux didn't quit"
    sleep 1
    waited=$((waited + 1))
done

# Nothing of any user may run from the install: its helper processes can outlive
# the launcher briefly, so give them the rest of the wait.
running_from_install() {
    for p in "$PROC_DIR"/[0-9]*; do
        exe=$(readlink "$p/exe" 2>/dev/null) || continue
        case "$exe" in
        "$INSTALL_ROOT"/*) return 0 ;;
        esac
    done
    return 1
}
while running_from_install; do
    [ "$waited" -lt "$QUIT_WAIT" ] || die "AgentMux is still running (for another user?), so it can't be replaced"
    sleep 1
    waited=$((waited + 1))
done

# --- the install ---
if [ "$KIND" = deb ]; then
    DOWN=
    [ "$GO_BACK" = 1 ] && DOWN=--allow-downgrades
    if command -v apt-get >/dev/null 2>&1; then
        # shellcheck disable=SC2086
        DEBIAN_FRONTEND=noninteractive apt-get install -y $DOWN --no-install-recommends -o Dpkg::Options::=--force-confold "$COPY" >&2 \
            || die "apt-get couldn't install $NAME"
    else
        dpkg --install "$COPY" >&2 || die "dpkg couldn't install $NAME"
    fi
elif [ "$KIND" = pacman ]; then
    # The signature is required for this file whatever the system's setting for local files says; a downgrade (going back) is what
    # -U does when the file is older. No `pacman -Sy` here: a partial upgrade is not supported on Arch.
    PACCONF="$WORK/pacman.conf"
    sed '/^LocalFileSigLevel/d' "$PACMAN_CONF" | sed 's/^\[options\]/[options]\nLocalFileSigLevel = Required/' >"$PACCONF" \
        || die "can't read $PACMAN_CONF"
    grep -q '^LocalFileSigLevel = Required' "$PACCONF" || die "$PACMAN_CONF has no [options] section"
    pacman --config "$PACCONF" -U --noconfirm "$COPY" >&2 || die "pacman couldn't install $NAME"
else
    if [ "$GO_BACK" = 1 ]; then
        if command -v dnf >/dev/null 2>&1; then
            dnf downgrade -y "$COPY" >&2 || die "dnf couldn't install $NAME"
        elif command -v zypper >/dev/null 2>&1; then
            zypper --non-interactive install --oldpackage --allow-unsigned-rpm "$COPY" >&2 || die "zypper couldn't install $NAME"
        else
            rpm -U --oldpackage "$COPY" >&2 || die "rpm couldn't install $NAME"
        fi
    elif command -v dnf >/dev/null 2>&1; then
        dnf install -y "$COPY" >&2 || die "dnf couldn't install $NAME"
    elif command -v zypper >/dev/null 2>&1; then
        zypper --non-interactive install --allow-unsigned-rpm "$COPY" >&2 || die "zypper couldn't install $NAME"
    else
        rpm -U "$COPY" >&2 || die "rpm couldn't install $NAME"
    fi
fi

# Its record, for a later "go back": what it replaced and what it installed. The
# record is public (the launcher reads it to offer going back), so the folder and the
# file can be read by anyone; only this script writes them. Going back uses it up.
if [ "$GO_BACK" = 1 ]; then
    rm -f "$STATE_DIR/last-upgrade"
else
    mkdir -p "$STATE_DIR" && chmod 755 "$STATE_DIR" \
        && printf 'from=%s\nto=%s\n' "$INSTALLED" "$VERSION" >"$STATE_DIR/last-upgrade" \
        && chmod 644 "$STATE_DIR/last-upgrade" 2>/dev/null
fi
exit 0
