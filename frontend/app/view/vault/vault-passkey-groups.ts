// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A login and its passkeys, together in the list (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §5.3): an account
// can hold several passkeys, and each is its own entry, so the list puts each directly under the login of the same site and user name.
// Only the order and a label change; no entry is merged, hidden or counted twice.

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import { siteOf } from "./vault-clip";

/** What says two entries are one account: the same Vault, the site's host and the user name, without case. Empty when either is missing. */
function accountOf(e: VaultEntryInfo): string {
    const site = e.fields.site ? siteOf(e.fields.site).toLowerCase() : "";
    const user = (e.fields.username ?? "").trim().toLowerCase();
    return site && user ? `${e.vault_id}\n${site}\n${user}` : "";
}

export interface Grouped {
    /** The entries in the order to show: each passkey right after its login. */
    rows: VaultEntryInfo[];
    /** For each passkey shown under a login, the login's label (by the passkey's id). */
    under: Record<string, string>;
}

/** `entries` with each passkey moved to follow the login of its account, when that login is among them. A passkey whose login is not
 *  there (a narrowed list, another section's login, no user name) keeps its own place. Two logins of one account: the first has them. */
export function groupPasskeys(entries: VaultEntryInfo[]): Grouped {
    const loginOf = new Map<string, VaultEntryInfo>();
    for (const e of entries) {
        const account = e.kind === "login" ? accountOf(e) : "";
        if (account && !loginOf.has(account)) loginOf.set(account, e);
    }
    const passkeysOf = new Map<string, VaultEntryInfo[]>();
    const under: Record<string, string> = {};
    for (const e of entries) {
        const login = e.kind === "passkey" ? loginOf.get(accountOf(e)) : undefined;
        if (!login) continue;
        passkeysOf.set(login.id, [...(passkeysOf.get(login.id) ?? []), e]);
        under[e.id] = login.label;
    }
    const rows: VaultEntryInfo[] = [];
    for (const e of entries) {
        if (under[e.id] !== undefined) continue;
        rows.push(e, ...(passkeysOf.get(e.id) ?? []));
    }
    return { rows, under };
}
