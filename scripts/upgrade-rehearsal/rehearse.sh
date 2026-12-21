#!/usr/bin/env bash
# The pre-publish upgrade rehearsal, Linux and macOS Headless slices (docs/specs/SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19.md, section 4).
#
# The previous release's own, unmodified Headless program upgrades itself to the real, signed candidate that is not published yet. The
# program reads GitHub's addresses and nothing else, so this makes those names point at a local server that holds the candidate's files,
# and trusts a CA made here for them: in this machine only, which must be a disposable one (a GitHub-hosted runner). Nothing is
# published, no second release or tag exists, and nothing a person can reach serves the candidate.
#
# Usage:  rehearse.sh <previous version, like 0.60.89> <candidate tag, like v0.60.90> <release folder (dist-flat/)> <UPGRADE_FLOOR file>
#
# The release folder holds the candidate's files as `publish` uploads them, the signed manifest included. Needs Linux x64, passwordless
# sudo (the runner has it), openssl, curl, node and tar; Linux x64 or macOS arm64 (the system keychain takes the CA there, and `security`
# and `dscacheutil` stand in for update-ca-certificates and the hosts cache). Exit: 0 every case passed; 1 a case failed; 2 bad arguments or a machine this
# must not run on.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
FROM="${1:-}"
TAG="${2:-}"
REL="${3:-}"
FLOOR="${4:-}"
{ [[ "$FROM" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] && [[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] && [ -d "$REL" ] && [ -f "$FLOOR" ]; } \
    || { echo "usage: rehearse.sh <previous version> <candidate tag> <release folder> <UPGRADE_FLOOR file>" >&2; exit 2; }
TO="${TAG#v}"
REL="$(cd "$REL" && pwd)"
FLOOR="$(cd "$(dirname "$FLOOR")" && pwd)/$(basename "$FLOOR")"

# The CA and the hosts entry go into the machine's own files: only a machine that is thrown away after the job may take them. A
# self-hosted runner is somebody's machine, so the job refuses to run there (REHEARSAL_DISPOSABLE is for a container made for a trial by
# hand; the workflows never set it).
if [ "${RUNNER_ENVIRONMENT:-}" != "github-hosted" ] && [ "${REHEARSAL_DISPOSABLE:-}" != "yes" ]; then
    echo "::error::the upgrade rehearsal changes the machine's trust store and hosts file: it runs on a GitHub-hosted runner only (RUNNER_ENVIRONMENT is '${RUNNER_ENVIRONMENT:-}')"
    exit 2
fi
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) OS=linux; PLAT=linux-x64 ;;
    Darwin-arm64) OS=macos; PLAT=macos-arm64 ;;
    *) echo "::error::the rehearsal needs Linux x64 or macOS arm64"; exit 2 ;;
esac
sudo -n true 2>/dev/null || { echo "::error::the rehearsal needs passwordless sudo (a hosted runner has it)"; exit 2; }
for tool in openssl curl node tar; do command -v "$tool" >/dev/null || { echo "::error::$tool is needed"; exit 2; }; done
[ "$(printf '%s\n%s\n' "$FROM" "$TO" | sort -V | head -n 1)" = "$FROM" ] && [ "$FROM" != "$TO" ] || { echo "::error::the candidate $TO is not newer than the previous release $FROM, so the program under test would not treat it as an upgrade"; exit 2; }
PKG="agentmux-headless-$TO-$PLAT.tar.gz"
[ -f "$REL/$PKG" ] || { echo "::error::$PKG is not in the release folder"; exit 2; }

# macOS: BSD sed and shasum; the hosted runner's openssl 3 is Homebrew's (the system one is LibreSSL, which lacks what the CA needs).
if [ "$OS" = macos ]; then
    SED_I=(sed -i ''); sha256() { shasum -a 256 | cut -d' ' -f1; }
    OPENSSL="$(brew --prefix openssl@3 2>/dev/null)/bin/openssl"; [ -x "$OPENSSL" ] || OPENSSL="$(command -v openssl)"
else
    SED_I=(sed -i); sha256() { sha256sum | cut -d' ' -f1; }
    OPENSSL="$(command -v openssl)"
fi

W="$(mktemp -d)"
SERVE_PID=""
HOSTS_MARK="# agentmux-upgrade-rehearsal"
CA_FILE="/usr/local/share/ca-certificates/agentmux-upgrade-rehearsal.crt"
PORT_SETTING="net.ipv4.ip_unprivileged_port_start"
PORT_WAS="$([ "$OS" = linux ] && sysctl -n "$PORT_SETTING" 2>/dev/null || echo 1024)"

# macOS has no `timeout`: a perl alarm stands in for it (the alarm outlives the exec).
bounded() { local limit="$1"; shift; perl -e 'alarm shift; exec @ARGV or exit 127' "$limit" "$@"; }

undo() {
    [ -z "$SERVE_PID" ] || kill "$SERVE_PID" 2>/dev/null || true
    # The machine is thrown away after the job, but later steps of this job still talk to GitHub: put its names back.
    sudo -n "${SED_I[@]}" "/$HOSTS_MARK\$/d" /etc/hosts 2>/dev/null || true
    if [ "$OS" = macos ]; then
        # Each step is bounded and says it ran: on the first macOS run this part of the cleanup never ended and held the job to its limit.
        echo "   (cleanup) the runner's names and trust are put back"
        bounded 30 sudo -n dscacheutil -flushcache 2>/dev/null || true
        if [ -f "$W/ca.crt" ]; then bounded 60 sudo -n security remove-trusted-cert -d "$W/ca.crt" >/dev/null 2>&1 || echo "the throwaway CA was not removed from the keychain (the runner is thrown away)"; fi
        echo "   (cleanup) done"
    else
        if [ -f "$CA_FILE" ]; then sudo -n rm -f "$CA_FILE" && sudo -n update-ca-certificates --fresh >/dev/null 2>&1 || true; fi
        sudo -n sysctl -w "$PORT_SETTING=$PORT_WAS" >/dev/null 2>&1 || true
    fi
    rm -rf "$W"
}
trap undo EXIT

# 1. The previous release's own program, from its real release and checked against that release's own signed manifest, before the
#    network is changed (it is fetched from the real github.com).
echo "== the previous release, v$FROM"
PREV="$W/previous"
mkdir -p "$PREV"
PREV_PKG="agentmux-headless-$FROM-$PLAT.tar.gz"
for f in "$PREV_PKG" "AgentMux-$FROM-manifest.json" "AgentMux-$FROM-envelope.json" "AgentMux-$FROM-envelope.json.sig" "AgentMux-$FROM-envelope.json.sshsig"; do
    curl -fsSL --retry 3 --retry-delay 5 -o "$PREV/$f" "https://github.com/agentmuxai/agentmux/releases/download/v$FROM/$f" || { echo "::error::could not download $f of v$FROM"; exit 1; }
done
KEY_ID="$(cut -d' ' -f1 < "$PREV/AgentMux-$FROM-envelope.json.sig" | head -n 1)"
# Its signature against the keys this commit pins, and the package against what it signed.
node "$ROOT/scripts/release-manifest.mjs" verify --dir "$PREV" --tag "v$FROM" --id "$KEY_ID" --keys-file "$ROOT/crates/common/update-keys.json"
node -e '
    const { createHash } = require("node:crypto");
    const { readFileSync } = require("node:fs");
    const [dir, name, version] = process.argv.slice(1);
    const m = JSON.parse(readFileSync(`${dir}/AgentMux-${version}-manifest.json`, "utf8"));
    const f = m.files.find((x) => x.name === name);
    if (!f) throw new Error(`${name} is not in the signed manifest of v${version}`);
    const bytes = readFileSync(`${dir}/${name}`);
    const got = createHash("sha256").update(bytes).digest("hex");
    if (got !== f.sha256 || bytes.length !== f.size) throw new Error(`${name} is not what v${version} signed (sha256 ${got})`);
    console.log(`${name} is what v${version} signed`);
' "$PREV" "$PREV_PKG" "$FROM"

# 2. A CA for the three names, made here and thrown away: it can sign for those names only, and nothing keeps its key.
echo "== a throwaway CA for GitHub's three names"
NAMES="api.github.com github.com raw.githubusercontent.com"
(
    cd "$W"
    "$OPENSSL" ecparam -name prime256v1 -genkey -noout -out ca.key
    "$OPENSSL" req -x509 -new -key ca.key -sha256 -days 1 -subj "/CN=AgentMux upgrade rehearsal CA (throwaway)" \
        -addext "basicConstraints=critical,CA:TRUE,pathlen:0" -addext "keyUsage=critical,keyCertSign,cRLSign" \
        -addext "nameConstraints=critical,permitted;DNS:api.github.com,permitted;DNS:github.com,permitted;DNS:raw.githubusercontent.com" -out ca.crt
    "$OPENSSL" ecparam -name prime256v1 -genkey -noout -out server.key
    "$OPENSSL" req -new -key server.key -subj "/CN=github.com" -out server.csr
    printf 'subjectAltName=DNS:api.github.com,DNS:github.com,DNS:raw.githubusercontent.com\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n' > server.ext
    "$OPENSSL" x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 1 -sha256 -extfile server.ext -out server.crt
    "$OPENSSL" verify -CAfile ca.crt server.crt
)
if [ "$OS" = macos ]; then
    # The CA is trusted for TLS in the system keychain of this runner; the name constraint keeps it to GitHub's three names.
    sudo -n security add-trusted-cert -d -r trustRoot -p ssl -k /Library/Keychains/System.keychain "$W/ca.crt"
    BIND=0.0.0.0   # macOS lets an ordinary user take a low port on the wildcard address only
else
    sudo -n install -m 0644 "$W/ca.crt" "$CA_FILE"
    sudo -n update-ca-certificates >/dev/null
    # The server answers on 443 as an ordinary user.
    sudo -n sysctl -w "$PORT_SETTING=443" >/dev/null
    BIND=127.0.0.1
fi
for n in $NAMES; do echo "127.0.0.1 $n $HOSTS_MARK" | sudo -n tee -a /etc/hosts >/dev/null; done
[ "$OS" != macos ] || { sudo -n dscacheutil -flushcache; sudo -n killall -HUP mDNSResponder 2>/dev/null || true; }

# 3. The candidate's files, served as GitHub's.
echo "== serving $TAG's files as GitHub"
TAMPER_FLAG="$W/tamper"
node "$ROOT/scripts/test-release/serve.mjs" --hosts --dir "$REL" --tag "$TAG" --floor "$FLOOR" --cert "$W/server.crt" --key "$W/server.key" \
    --port 443 --bind "$BIND" --tamper "$PKG" --tamper-flag "$TAMPER_FLAG" >"$W/serve.log" 2>&1 &
SERVE_PID=$!
for _ in $(seq 1 30); do
    curl -fsS -o /dev/null "https://api.github.com/repos/agentmuxai/agentmux/releases/latest" 2>/dev/null && break
    kill -0 "$SERVE_PID" 2>/dev/null || { echo "::error::the local source stopped"; cat "$W/serve.log"; exit 1; }
    sleep 1
done
# What the program will see, over the system's trust store: the candidate is the latest release, and a changed file is changed.
latest="$(curl -fsS https://api.github.com/repos/agentmuxai/agentmux/releases/latest | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>console.log(JSON.parse(s).tag_name))')" \
    || { echo "::error::the local source did not answer over the system's trust store"; cat "$W/serve.log"; exit 1; }
[ "$latest" = "$TAG" ] || { echo "::error::the local source says the latest release is '$latest', not $TAG"; cat "$W/serve.log"; exit 1; }
real_sha="$(sha256 < "$REL/$PKG")"
served_sha="$(curl -fsS "https://github.com/agentmuxai/agentmux/releases/download/$TAG/$PKG" | sha256)" || true
[ "$served_sha" = "$real_sha" ] || { echo "::error::the local source does not serve the candidate's package as it is"; exit 1; }
echo "the local source answers as GitHub: latest is $latest, and $PKG is served unchanged ($real_sha)"

# 4. The cases.
set +e
REHEARSAL_TAMPER_FLAG="$TAMPER_FLAG" "$ROOT/scripts/headless-upgrade-harness/run.sh" rehearsal "$FROM" "$TO" "$PREV/$PREV_PKG" "$REL"
status=$?
set -e
[ "$status" -eq 0 ] || echo "::error::the upgrade rehearsal from v$FROM to $TAG failed: see the cases above"
exit "$status"
