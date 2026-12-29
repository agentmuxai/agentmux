// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the pane makes of a refusal for a locked system keyring (Linux). */

import { loadVaultKeyring } from "@/app/view/vault/vault-store";

/** Whether srv refused because the keyring is locked: known by the reason code in front, not by the words. */
export function isKeyringLockedRefusal(message: string): boolean {
    return message.includes("KEYRING_LOCKED: ");
}

/** What to do about something sealed with a Vault key AgentMux can't read, in srv's words (`vault_key_fix`). The lock
 *  is why only while the keyring is locked and the key has not been read; a look that fails says nothing of a lock. */
export async function vaultKeyFix(): Promise<string> {
    const s = await loadVaultKeyring().catch(() => undefined);
    return s?.keyring_locked && !s.vault_opens
        ? "unlock your keyring with Unlock in the Vault and open it again"
        : "restore the Vault key and open it again";
}
