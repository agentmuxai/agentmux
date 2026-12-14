#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# Runs the Vault's PAM bindings against the system's real PAM (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §9).
# It makes a throwaway user with a random password, runs scripts/vault-pam-check as that user through the `login` service and
# through an `agentmux` service file that includes it, and removes both. It changes the machine's users and /etc/pam.d, so it
# only runs where it is told it may: a CI runner (CI=true) or a throwaway container (AMX_PAM_CHECK_OK=1).
set -euo pipefail

if [ "${CI:-}" != "true" ] && [ "${AMX_PAM_CHECK_OK:-}" != "1" ]; then
    echo "vault-pam-check: this makes a user and a PAM service file; run it in CI or a throwaway container (AMX_PAM_CHECK_OK=1)" >&2
    exit 2
fi

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
user="amxpamtest"
service_file="/etc/pam.d/agentmux"
bin="/tmp/vault-pam-check"

if [ -e "$service_file" ]; then
    echo "vault-pam-check: $service_file already exists; not touching it" >&2
    exit 2
fi
if id "$user" >/dev/null 2>&1; then
    echo "vault-pam-check: the user $user already exists; not touching it" >&2
    exit 2
fi

(cd "$here/vault-pam-check" && cargo build)
sudo install -m 755 "$here/vault-pam-check/target/debug/vault-pam-check" "$bin"

cleanup() {
    sudo rm -f "$service_file" "$bin"
    sudo userdel -r "$user" >/dev/null 2>&1 || true
}
trap cleanup EXIT

password="$(openssl rand -hex 12)"
sudo useradd --create-home --shell /bin/bash "$user"
echo "$user:$password" | sudo chpasswd

status=0
for service in login agentmux; do
    if [ "$service" = "agentmux" ]; then
        echo "auth include login" | sudo tee "$service_file" >/dev/null
    fi
    echo "== service $service"
    sudo -u "$user" env AMX_PAM_USER="$user" AMX_PAM_PASSWORD="$password" AMX_PAM_SERVICE="$service" "$bin" || status=1
done
exit "$status"
