#!/usr/bin/env bash
# agentmux-install-update.test.sh -- tests for agentmux-install-update.sh, the root helper that
# installs an AgentMux .deb, .rpm or Arch package, with the package tools, curl and /proc replaced by fakes.
# No network, no root. Run: bash scripts/agentmux-install-update.test.sh (exit 0 = all pass)
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HELPER="$HERE/agentmux-install-update.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"; [ -n "${SLEEPER:-}" ] && kill "$SLEEPER" 2>/dev/null' EXIT
pass=0; fail=0
ok()  { pass=$((pass+1)); printf '  PASS  %s\n' "$1"; }
bad() { fail=$((fail+1)); printf '  FAIL  %s\n     -> %s\n' "$1" "${2:-}"; }

BIN="$TMP/bin"; mkdir -p "$BIN"
fake() { printf '#!/bin/sh\n%s\n' "$2" > "$BIN/$1"; chmod +x "$BIN/$1"; }
fake uname 'echo x86_64'
fake curl 'echo "$*" >> "$FAKE_CURL_LOG"
case "$*" in
*" -w "*) # a signed-release file: into -o, its status code on stdout
  for a in "$@"; do [ "${prev:-}" = -o ] && out=$a; prev=$a; url=$a; done
  name=${url##*/}
  if [ -n "${FAKE_SIGNED_FAIL:-}" ]; then printf 503
  elif [ -f "$FAKE_SIGNED_DIR/$name" ]; then cp "$FAKE_SIGNED_DIR/$name" "$out"; printf 200
  else printf 404; fi;;
*/arch/x86_64/*.sig) [ -z "${FAKE_SIG_MISSING:-}" ] || exit 22; printf "signature bytes";;
*/download/*) case "$*" in *" -L "*" --proto-redir =https "*) cat "$FAKE_DOWNLOAD";; esac;;
*) cat "$FAKE_LISTING";;
esac'
fake dpkg-query 'case "$1" in -S) [ "$FAKE_OWNER" = deb ];; -W) printf %s "$FAKE_INSTALLED";; esac'
fake dpkg-deb 'case "$3" in Package) echo "$FAKE_NAME";; Version) echo "$FAKE_VERSION";; Architecture) echo "${FAKE_ARCH:-amd64}";; esac'
fake dpkg '[ "$1" = --compare-versions ] && [ "$3" = gt ] && [ "$(printf "%s\n%s\n" "$2" "$4" | sort -V | tail -1)" = "$2" ] && [ "$2" != "$4" ]'
fake rpm 'case "$1" in
  -qf) [ "$FAKE_OWNER" = rpm ];;
  -qp) case "$3" in *NAME*) printf %s "$FAKE_NAME";; *VERSION*) printf %s "$FAKE_VERSION";; *ARCH*) printf %s "${FAKE_ARCH:-x86_64}";; esac;;
  -q) printf %s "$FAKE_INSTALLED";;
  --eval) v=$(echo "$2" | sed "s/.*vercmp(.\(.*\)., .\(.*\).)).*/\1 \2/"); set -- $v
          if [ "$1" = "$2" ]; then echo 0; elif [ "$(printf "%s\n%s\n" "$1" "$2" | sort -V | tail -1)" = "$1" ]; then echo 1; else echo -1; fi;;
esac'
# pacman: -Qoq (who owns a file), -Q (the installed version, <version>-<release>), and the install, which keeps the conf it was given.
fake pacman 'case "$1" in
  -Qoq) [ "$FAKE_OWNER" = pacman ] && echo agentmux;;
  -Q) [ -n "$FAKE_INSTALLED" ] && echo "agentmux $FAKE_INSTALLED-1";;
  --config) echo "pacman $*" >> "$FAKE_LOG"; cp "$2" "$FAKE_LOG.conf";;
esac'
fake pacman-key '[ "$1" = --verify ] && [ -z "${FAKE_UNTRUSTED:-}" ] && [ -f "$2" ]'
fake bsdtar 'printf "pkgname = %s\npkgver = %s-1\narch = %s\n" "$FAKE_NAME" "$FAKE_VERSION" "${FAKE_ARCH:-x86_64}"'
fake vercmp 'if [ "$1" = "$2" ]; then echo 0; elif [ "$(printf "%s\n%s\n" "$1" "$2" | sort -V | tail -1)" = "$1" ]; then echo 1; else echo -1; fi'
fake apt-get 'echo "apt-get $*" >> "$FAKE_LOG"'
fake dnf 'echo "dnf $*" >> "$FAKE_LOG"'
fake sleep 'exec /bin/sleep 0.05'

# A release listing in GitHub's pretty-printed form, listing one file with its digest.
listing() { # name sha256
    cat > "$TMP/listing.json" <<JSON
{
  "tag_name": "v0.60.2",
  "assets": [
    {
      "id": 1,
      "name": "other.AppImage",
      "uploader": { "login": "x" },
      "size": 5,
      "digest": "sha256:$(printf '0%.0s' $(seq 64))"
    },
    {
      "id": 2,
      "name": "$1",
      "uploader": { "login": "x" },
      "size": 5,
      "digest": "sha256:$2"
    }
  ]
}
JSON
}

run() { # runs the helper with the fakes; args are the helper's. Output in $TMP/out, status in $?
    : > "$TMP/log"; : > "$TMP/curl.log"
    env -i HOME="$TMP" AGENTMUX_HELPER_TEST=1 AGENTMUX_HELPER_PATH="$BIN" AGENTMUX_QUIT_WAIT="${QUIT_WAIT:-2}" \
        AGENTMUX_CACHE_DIR="$TMP/cache" AGENTMUX_STATE_DIR="$TMP/state" AGENTMUX_INSTALL_ROOT="$TMP/opt" AGENTMUX_PROC_DIR="$TMP/proc" \
        AGENTMUX_DOWNLOAD_BASE="${DOWNLOAD_BASE:-https://example.test/download}" FAKE_DOWNLOAD="$TMP/download" FAKE_LISTING="$TMP/listing.json" FAKE_LOG="$TMP/log" FAKE_CURL_LOG="$TMP/curl.log" FAKE_SIGNED_DIR="$TMP/signed" FAKE_SIGNED_FAIL="${FAKE_SIGNED_FAIL:-}" FAKE_UNTRUSTED="${FAKE_UNTRUSTED:-}" FAKE_SIG_MISSING="${FAKE_SIG_MISSING:-}" AGENTMUX_PACKAGES_BASE="${PACKAGES_BASE:-https://example.test/packages}" AGENTMUX_PACMAN_CONF="$TMP/pacman.conf" AGENTMUX_HELPER_STRICT_BASE="${STRICT_BASE:-}" FAKE_OWNER="${FAKE_OWNER:-deb}" FAKE_INSTALLED="${FAKE_INSTALLED-0.60.1}" \
        FAKE_NAME="${FAKE_NAME:-agentmux}" FAKE_VERSION="${FAKE_VERSION:-0.60.2}" FAKE_ARCH="${FAKE_ARCH:-}" \
        sh "$HELPER" "$@" > "$TMP/out" 2> "$TMP/err"
}
mkdir -p "$TMP/proc" "$TMP/opt/bin" "$TMP/signed"
# The install's launcher, whose --verify-update checks the file against the signed manifest (tested in
# Rust, crates/launcher/src/verify_update.rs). Here it only answers as told: 10 = the release predates signing.
cat > "$TMP/opt/bin/agentmux-launcher" <<LAUNCHER
#!/bin/sh
printf "%s|" "\$@" > "$TMP/verify.args"
cat "$TMP/verify.msg" >&2
exit \$(cat "$TMP/verify.rc")
LAUNCHER
chmod +x "$TMP/opt/bin/agentmux-launcher"
verify() { printf '%s' "$1" > "$TMP/verify.rc"; printf '%s' "${2:-}" > "$TMP/verify.msg"; }
verify 10

deb="$TMP/updates/AgentMux_0.60.2_amd64.deb"; rpm="$TMP/updates/AgentMux-0.60.2-1.x86_64.rpm"
mkdir -p "$TMP/updates"; printf 'deb bytes' > "$deb"; printf 'rpm bytes' > "$rpm"
sha() { sha256sum < "$1" | awk '{print $1}'; }
dead_pid=999999

listing "AgentMux_0.60.2_amd64.deb" "$(sha "$deb")"
FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?
if [ $st = 0 ] && grep -q '^READY$' "$TMP/out" && grep -q 'apt-get install -y --no-install-recommends' "$TMP/log" && grep -q 'to=0.60.2' "$TMP/state/last-upgrade" && [ "$(stat -c %a "$TMP/state/last-upgrade")" = 644 ] && [ "$(stat -c %a "$TMP/state")" = 755 ]; then ok "a good .deb: checked, READY, installed through apt-get, recorded where the launcher can read it, not where anyone can write"; else bad "a good .deb" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log")"; fi

refused() { # name; expects a non-zero status, no READY and no install
    if [ "$st" != 0 ] && ! grep -q READY "$TMP/out" && [ ! -s "$TMP/log" ]; then ok "$1 ($(tail -1 "$TMP/err" | sed 's/agentmux-install-update: //'))"; else bad "$1" "status $st out=$(cat "$TMP/out") err=$(cat "$TMP/err") log=$(cat "$TMP/log")"; fi
}

printf x > "$TMP/updates/other.deb"
FAKE_OWNER=deb run "$TMP/updates/other.deb" 0.60.2 $dead_pid; st=$?; refused "a file that isn't the release's name"
ln -sf "$deb" "$TMP/updates/link"; cp "$deb" "$TMP/real.deb"; ln -sf "$TMP/real.deb" "$TMP/updates/AgentMux_0.60.3_amd64.deb"
FAKE_OWNER=deb run "$TMP/updates/AgentMux_0.60.3_amd64.deb" 0.60.3 $dead_pid; st=$?; refused "a symlink"
printf 'tampered' > "$TMP/updates/AgentMux_0.60.2_amd64.deb"
FAKE_OWNER=deb run "$TMP/updates/AgentMux_0.60.2_amd64.deb" 0.60.2 $dead_pid; st=$?; refused "a file that doesn't match GitHub's checksum"
printf 'deb bytes' > "$deb"
FAKE_OWNER=deb FAKE_VERSION=0.60.9 run "$deb" 0.60.2 $dead_pid; st=$?; refused "a package whose version isn't the one asked for"
FAKE_OWNER=deb FAKE_NAME=other run "$deb" 0.60.2 $dead_pid; st=$?; refused "a package that isn't agentmux"
FAKE_OWNER=deb FAKE_ARCH=arm64 run "$deb" 0.60.2 $dead_pid; st=$?; refused "a package for another architecture"
FAKE_OWNER=deb FAKE_INSTALLED=0.60.2 run "$deb" 0.60.2 $dead_pid; st=$?; refused "the version that is already installed"
FAKE_OWNER=deb FAKE_INSTALLED=0.61.0 run "$deb" 0.60.2 $dead_pid; st=$?; refused "an older version than the installed one"
FAKE_OWNER=rpm run "$deb" 0.60.2 $dead_pid; st=$?; refused "a .deb on an install owned by rpm"
run "$deb" 0.60.2 abc; st=$?; refused "a process id that isn't a number"
run "relative.deb" 0.60.2 $dead_pid; st=$?; refused "a relative path"
FAKE_OWNER=none run "$deb" 0.60.2 $dead_pid; st=$?; refused "an install neither dpkg nor rpm owns"
listing "AgentMux_0.60.9_amd64.deb" "$(sha "$deb")"
FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?; refused "a release whose listing doesn't name the file"
listing "AgentMux_0.60.2_amd64.deb" "$(sha "$deb")"

# A signed release (0.60.4 on): the three files are fetched from the release's own address, the
# install's launcher decides, and GitHub's API listing is not read at all.
for f in envelope.json envelope.json.sig manifest.json; do printf 'signed %s' "$f" > "$TMP/signed/AgentMux-0.60.2-$f"; done
verify 0
FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?
if [ $st = 0 ] && grep -q '^READY$' "$TMP/out" && grep -q 'apt-get install' "$TMP/log" && ! grep -q 'api\.github\.com\|releases/tags' "$TMP/curl.log" \
    && grep -q "download/v0.60.2/AgentMux-0.60.2-envelope.json\$" "$TMP/curl.log" && grep -q "download/v0.60.2/AgentMux-0.60.2-manifest.json\$" "$TMP/curl.log" \
    && grep -q -e "^--verify-update|0.60.2|.*/signed|.*/AgentMux_0.60.2_amd64.deb|installed:0.60.1|\$" "$TMP/verify.args"; then
    ok "a signed release: its files are fetched, the launcher verifies, GitHub's listing is not read, installed"
else bad "a signed release" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log" "$TMP/verify.args") curl: $(cat "$TMP/curl.log")"; fi
verify 1 "The signature on v0.60.2 doesn't match, so AgentMux won't download it. Don't install it; tell the AgentMux team."
FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?; refused "a file the signed manifest refuses"
grep -q "signature on v0.60.2 doesn't match" "$TMP/err" && ok "...and the person reads the launcher's own words" || bad "the refusal's message" "$(cat "$TMP/err")"
# The floor: the launcher is told the installed version the package database gives (the caller passes none), and says
# the refusal in its own words, which the person reads.
verify 0
FAKE_INSTALLED=0.57.3 FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?
if [ $st = 0 ] && grep -q "|installed:0.57.3|\$" "$TMP/verify.args"; then ok "the installed version comes from the package database (.deb)"; else bad "installed version (.deb)" "$(cat "$TMP/verify.args" "$TMP/err")"; fi
FAKE_INSTALLED=0.57.3 FAKE_OWNER=rpm run "$rpm" 0.60.2 $dead_pid; st=$?
if [ $st = 0 ] && grep -q "|installed:0.57.3|\$" "$TMP/verify.args"; then ok "the installed version comes from the package database (.rpm)"; else bad "installed version (.rpm)" "$(cat "$TMP/verify.args" "$TMP/err")"; fi
verify 1 "This AgentMux (0.57.3) is older than 0.60.2 can upgrade from; install 0.58.0 first, then upgrade."
FAKE_INSTALLED=0.57.3 FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?; refused "a release whose signed floor is above the installed version"
grep -q "install 0.58.0 first" "$TMP/err" && ! grep -q READY "$TMP/out" && [ ! -s "$TMP/log" ] && ok "...nothing is installed and the person reads which version to install first" || bad "the floor refusal" "$(cat "$TMP/out" "$TMP/err" "$TMP/log")"
verify 0
FAKE_OWNER=deb FAKE_INSTALLED= run "$deb" 0.60.2 $dead_pid; st=$?; refused "an install whose version the package database can't give"
verify 1 "The signature on v0.60.2 doesn't match, so AgentMux won't download it. Don't install it; tell the AgentMux team."
FAKE_SIGNED_FAIL=1 FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?; refused "a release whose files GitHub won't serve"
grep -q "|unreachable:GitHub didn't answer|\$" "$TMP/verify.args" && ok "...which the launcher is told is unreachable, not unsigned" || bad "the unreachable hand-over" "$(cat "$TMP/verify.args")"
rm -f "$TMP/opt/bin/agentmux-launcher"
FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?; refused "an install without its launcher to check the signature"
cat > "$TMP/opt/bin/agentmux-launcher" <<LAUNCHER
#!/bin/sh
printf "%s|" "\$@" > "$TMP/verify.args"
cat "$TMP/verify.msg" >&2
exit \$(cat "$TMP/verify.rc")
LAUNCHER
chmod +x "$TMP/opt/bin/agentmux-launcher"
rm -f "$TMP/signed"/*; verify 10
for base in https://github.com/agentmuxai/agentmux-evil/releases/download https://github.com/agentmux/agentmux/releases/download https://github.com/agentmuxai/agentmux/releases/download/ http://github.com/agentmuxai/agentmux/releases/download https://github.com.evil.test/agentmuxai/agentmux/releases/download; do
    STRICT_BASE=1 DOWNLOAD_BASE=$base FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?; refused "a release address that is nearly AgentMux's ($base)"
done
STRICT_BASE=1 DOWNLOAD_BASE=https://github.com/agentmuxai/agentmux/releases/download FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?
if grep -q "releases/download/v0.60.2/AgentMux-0.60.2-envelope.json" "$TMP/curl.log"; then ok "AgentMux's own release address is the one fetched from"; else bad "the real address" "$(cat "$TMP/curl.log" "$TMP/err")"; fi

# AgentMux is still running: from the launcher the helper was told about, or from the install by anyone.
/bin/sleep 30 & SLEEPER=$!
QUIT_WAIT=1 FAKE_OWNER=deb run "$deb" 0.60.2 $SLEEPER; st=$?
if [ $st != 0 ] && grep -q READY "$TMP/out" && [ ! -s "$TMP/log" ] && grep -q "didn't quit" "$TMP/err"; then ok "a launcher that doesn't quit in time: READY, then nothing installed"; else bad "the launcher never quits" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log")"; fi
kill $SLEEPER 2>/dev/null; SLEEPER=
mkdir -p "$TMP/proc/4242"; ln -sf "$TMP/opt/bin/agentmux-cef" "$TMP/proc/4242/exe"
QUIT_WAIT=1 FAKE_OWNER=deb run "$deb" 0.60.2 $dead_pid; st=$?
if [ $st != 0 ] && [ ! -s "$TMP/log" ] && grep -q "still running" "$TMP/err"; then ok "another user's AgentMux still running from the install blocks it"; else bad "a process still runs from the install" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log")"; fi
rm -rf "$TMP/proc/4242"

# An .rpm, through dnf.
listing "AgentMux-0.60.2-1.x86_64.rpm" "$(sha "$rpm")"
FAKE_OWNER=rpm run "$rpm" 0.60.2 $dead_pid; st=$?
if [ $st = 0 ] && grep -q '^READY$' "$TMP/out" && grep -q '^dnf install -y ' "$TMP/log"; then ok "a good .rpm: checked and installed through dnf"; else bad "a good .rpm" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log")"; fi
FAKE_OWNER=rpm FAKE_INSTALLED=0.60.2 run "$rpm" 0.60.2 $dead_pid; st=$?; refused "an .rpm that isn't newer (rpm's own comparison)"

# Going back: only to the version the last upgrade replaced, once, downloaded by the helper itself.
old_deb="$TMP/old.deb"; printf 'old deb bytes' > "$old_deb"; old_rpm="$TMP/old.rpm"; printf 'old rpm bytes' > "$old_rpm"
record() { mkdir -p "$TMP/state"; printf 'from=%s\nto=%s\n' "$1" "$2" > "$TMP/state/last-upgrade"; }
listing "AgentMux_0.60.1_amd64.deb" "$(sha "$old_deb")"; cp "$old_deb" "$TMP/download"
record 0.60.1 0.60.2
FAKE_OWNER=deb FAKE_INSTALLED=0.60.2 FAKE_VERSION=0.60.1 run --go-back 0.60.1 $dead_pid; st=$?
if [ $st = 0 ] && grep -q '^READY$' "$TMP/out" && grep -q 'apt-get install -y --allow-downgrades' "$TMP/log" && [ ! -e "$TMP/state/last-upgrade" ]; then ok "going back (.deb): downloaded, checked, installed with a downgrade, record used up"; else bad "go back .deb" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log")"; fi
grep -q "^--verify-update|0.60.1|" "$TMP/verify.args" && ! grep -q "installed:" "$TMP/verify.args" && ok "going back is not an upgrade: the launcher is told no installed version, so no floor is held" || bad "go back passes no installed version" "$(cat "$TMP/verify.args")"
FAKE_OWNER=deb FAKE_INSTALLED=0.60.2 FAKE_VERSION=0.60.1 run --go-back 0.60.1 $dead_pid; st=$?; refused "going back twice (the record is used up)"
record 0.60.0 0.60.2
FAKE_OWNER=deb FAKE_INSTALLED=0.60.2 FAKE_VERSION=0.60.1 run --go-back 0.60.1 $dead_pid; st=$?; refused "going back to a version the last upgrade didn't replace"
record 0.60.1 0.60.2
FAKE_OWNER=deb FAKE_INSTALLED=0.60.3 FAKE_VERSION=0.60.1 run --go-back 0.60.1 $dead_pid; st=$?; refused "going back from a version the last upgrade didn't install"
printf 'tampered' > "$TMP/download"
FAKE_OWNER=deb FAKE_INSTALLED=0.60.2 FAKE_VERSION=0.60.1 run --go-back 0.60.1 $dead_pid; st=$?; refused "a download that doesn't match GitHub's checksum"
cp "$old_deb" "$TMP/download"
FAKE_OWNER=deb FAKE_INSTALLED=0.60.2 FAKE_VERSION=0.60.1 run --go-back 0.60.1 abc; st=$?; refused "going back with a process id that isn't a number"
FAKE_OWNER=deb FAKE_INSTALLED=0.60.2 FAKE_VERSION=0.60.1 run --go-back 0.60.1; st=$?; refused "going back without a process id"
listing "AgentMux-0.60.1-1.x86_64.rpm" "$(sha "$old_rpm")"; cp "$old_rpm" "$TMP/download"
FAKE_OWNER=rpm FAKE_INSTALLED=0.60.2 FAKE_VERSION=0.60.1 run --go-back 0.60.1 $dead_pid; st=$?
if [ $st = 0 ] && grep -q '^dnf downgrade -y ' "$TMP/log"; then ok "going back (.rpm): installed through dnf downgrade"; else bad "go back .rpm" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log")"; fi
# An Arch package, through pacman, with the repository's signature checked against pacman's keyring.
pkg="$TMP/updates/agentmux-0.60.2-1-x86_64.pkg.tar.zst"; printf 'pkg bytes' > "$pkg"
printf '[options]\nHoldPkg = pacman\nLocalFileSigLevel = Optional\nSigLevel = Required DatabaseOptional\n\n[core]\nInclude = /etc/pacman.d/mirrorlist\n' > "$TMP/pacman.conf"
listing "agentmux-0.60.2-1-x86_64.pkg.tar.zst" "$(sha "$pkg")"
FAKE_OWNER=pacman run "$pkg" 0.60.2 $dead_pid; st=$?
if [ $st = 0 ] && grep -q '^READY$' "$TMP/out" && grep -q '^pacman --config .* -U --noconfirm .*agentmux-0.60.2-1-x86_64.pkg.tar.zst$' "$TMP/log" \
    && grep -q '^LocalFileSigLevel = Required$' "$TMP/log.conf" && ! grep -q 'LocalFileSigLevel = Optional' "$TMP/log.conf" && grep -q '^\[core\]' "$TMP/log.conf" \
    && grep -q 'packages/arch/x86_64/agentmux-0.60.2-1-x86_64.pkg.tar.zst.sig$' "$TMP/curl.log" && grep -q 'to=0.60.2' "$TMP/state/last-upgrade"; then
    ok "a good Arch package: checked, its repository signature fetched and verified, installed through pacman -U with the signature required"
else bad "a good Arch package" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log" "$TMP/curl.log")"; fi
FAKE_OWNER=pacman FAKE_UNTRUSTED=1 run "$pkg" 0.60.2 $dead_pid; st=$?; refused "a package whose signature pacman's keyring does not trust"
grep -q "doesn't trust AgentMux's repository key" "$TMP/err" && ok "...and the person reads what to do" || bad "the untrusted-key message" "$(cat "$TMP/err")"
FAKE_OWNER=pacman FAKE_SIG_MISSING=1 run "$pkg" 0.60.2 $dead_pid; st=$?; refused "a package the repository has no signature for"
FAKE_OWNER=pacman FAKE_VERSION=0.60.9 run "$pkg" 0.60.2 $dead_pid; st=$?; refused "an Arch package whose version isn't the one asked for"
FAKE_OWNER=pacman FAKE_NAME=agentmux-bin run "$pkg" 0.60.2 $dead_pid; st=$?; refused "an Arch package that isn't agentmux"
FAKE_OWNER=pacman FAKE_ARCH=aarch64 run "$pkg" 0.60.2 $dead_pid; st=$?; refused "an Arch package for another architecture"
FAKE_OWNER=pacman FAKE_INSTALLED=0.60.2 run "$pkg" 0.60.2 $dead_pid; st=$?; refused "the Arch version that is already installed"
FAKE_OWNER=pacman FAKE_INSTALLED=0.61.0 run "$pkg" 0.60.2 $dead_pid; st=$?; refused "an older Arch version than the installed one"
FAKE_OWNER=pacman run "$deb" 0.60.2 $dead_pid; st=$?; refused "a .deb on an install owned by pacman"
FAKE_OWNER=deb run "$pkg" 0.60.2 $dead_pid; st=$?; refused "an Arch package on an install owned by dpkg"
printf 'tampered' > "$pkg"; FAKE_OWNER=pacman run "$pkg" 0.60.2 $dead_pid; st=$?; refused "an Arch package that doesn't match GitHub's checksum"
printf 'pkg bytes' > "$pkg"
STRICT_BASE=1 PACKAGES_BASE=https://packages.agentmux.ai.evil.test FAKE_OWNER=pacman run "$pkg" 0.60.2 $dead_pid; st=$?; refused "a repository address that is nearly AgentMux's"
old_pkg="$TMP/old.pkg"; printf 'old pkg bytes' > "$old_pkg"; listing "agentmux-0.60.1-1-x86_64.pkg.tar.zst" "$(sha "$old_pkg")"; cp "$old_pkg" "$TMP/download"
record 0.60.1 0.60.2
FAKE_OWNER=pacman FAKE_INSTALLED=0.60.2 FAKE_VERSION=0.60.1 run --go-back 0.60.1 $dead_pid; st=$?
if [ $st = 0 ] && grep -q '^READY$' "$TMP/out" && grep -q '^pacman --config .* -U --noconfirm .*agentmux-0.60.1-1-x86_64.pkg.tar.zst$' "$TMP/log" && [ ! -e "$TMP/state/last-upgrade" ]; then ok "going back (Arch): downloaded, checked, signature verified, installed through pacman -U, record used up"; else bad "go back Arch" "status $st: $(cat "$TMP/out" "$TMP/err" "$TMP/log")"; fi
[ -z "$(ls -A "$TMP/cache" 2>/dev/null)" ] && ok "the root-only work folder is removed after every run" || bad "the work folder is left behind" "$(ls "$TMP/cache")"

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" = 0 ]
