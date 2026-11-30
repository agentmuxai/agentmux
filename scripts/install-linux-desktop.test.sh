#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# install-linux-desktop.test.sh — tests for scripts/install-linux-desktop.sh's agentmux:// registration
# (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18).
#
# What must hold: the hidden links entry declares x-scheme-handler/agentmux and starts the install's own file with the
# link after "--" (the launcher reads nothing after it but the link), and it is made the default handler unless the
# person chose another program for agentmux:// links.
#
# Usage: bash scripts/install-linux-desktop.test.sh    (exit 0 = all pass)

set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUT="$HERE/install-linux-desktop.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
PASS=0
FAIL=0

ok() { PASS=$((PASS + 1)); }
bad() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }

# A fake xdg-mime that answers `query default` with $CHOSEN and records `default` calls.
mkdir -p "$TMP/bin"
cat >"$TMP/bin/xdg-mime" <<'EOF'
#!/usr/bin/env bash
if [ "$1" = query ]; then printf '%s\n' "${CHOSEN:-}"; exit 0; fi
echo "$*" >>"$XDG_MIME_LOG"
EOF
chmod +x "$TMP/bin/xdg-mime"

# Runs the script for an AppImage at a path with a space, in a fresh home, as its AppRun does (links registered), or
# with REGISTER empty as `task dev` does.
run() {
  rm -rf "$TMP/home"
  mkdir -p "$TMP/home"
  : >"$TMP/mime.log"
  HOME="$TMP/home" PATH="$TMP/bin:$PATH" XDG_MIME_LOG="$TMP/mime.log" CHOSEN="$1" AGENTMUX_REGISTER_LINKS="${REGISTER-1}" \
    bash "$SUT" "/opt/My Apps/AgentMux.AppImage" agentmux-stable-1.2.3 >/dev/null 2>&1
}

LINKS="$TMP/home/.local/share/applications/agentmux-links.desktop"

# 1. Nothing chosen yet: the entry is written and made the default.
run ""
if [ -f "$LINKS" ]; then ok; else bad "the links entry was not written"; fi
if grep -qx 'Exec="/opt/My Apps/AgentMux.AppImage" -- %u' "$LINKS" 2>/dev/null; then ok; else bad "Exec is not the quoted AppImage with the link after --: $(grep '^Exec=' "$LINKS" 2>/dev/null)"; fi
if grep -qx 'MimeType=x-scheme-handler/agentmux;' "$LINKS" 2>/dev/null; then ok; else bad "the entry does not declare the scheme"; fi
if grep -qx 'NoDisplay=true' "$LINKS" 2>/dev/null; then ok; else bad "the entry shows in the app menu"; fi
if grep -qx 'default agentmux-links.desktop x-scheme-handler/agentmux' "$TMP/mime.log"; then ok; else bad "it was not made the default: $(cat "$TMP/mime.log")"; fi
if [ -f "$TMP/home/.local/share/applications/agentmux-stable-1.2.3.desktop" ]; then ok; else bad "the app's own entry is missing"; fi

# 2. Already ours: made the default again (idempotent).
run "agentmux-links.desktop"
if grep -q 'default agentmux-links.desktop' "$TMP/mime.log"; then ok; else bad "our own default was not kept"; fi

# 3. The person chose another program: left alone.
run "other-handler.desktop"
if [ -s "$TMP/mime.log" ]; then bad "another program's default was replaced: $(cat "$TMP/mime.log")"; else ok; fi
if [ -f "$LINKS" ]; then ok; else bad "the links entry was not written when another program is the default"; fi

# 4. A dev build (`task dev`, no AGENTMUX_REGISTER_LINKS): no links entry, and the default is left alone.
REGISTER="" run ""
if [ -e "$LINKS" ]; then bad "a dev build wrote the links entry"; else ok; fi
if [ -s "$TMP/mime.log" ]; then bad "a dev build changed the default: $(cat "$TMP/mime.log")"; else ok; fi
if [ -f "$TMP/home/.local/share/applications/agentmux-stable-1.2.3.desktop" ]; then ok; else bad "a dev build's app entry is missing"; fi

echo "install-linux-desktop: $PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
