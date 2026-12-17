// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The one muted line under an entry's label: the account or site, by kind, from the entry's plain fields
// (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md §4.1). It never holds a value; the
// masked tail is its own cell.

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import { CARD_BRANDS, expiryParts } from "./vault-card";
import { siteOf } from "./vault-clip";
import { vaultKind } from "./vault-kinds";

const SEP = " · ";
const join = (parts: Array<string | undefined>): string => parts.filter(Boolean).join(SEP);

/** A site as its host: `https://accounts.example.com/login` reads `accounts.example.com`. */
const host = (site: string | undefined): string | undefined => (site ? siteOf(site) : undefined);

/** A card's `04/27`, from the `YYYY-MM-DD` expiry srv keeps. */
function cardExpiry(expires: string | undefined): string | undefined {
    const p = expiryParts(expires);
    return p ? `exp ${p.month}/${p.year.slice(2)}` : undefined;
}

/** What an entry's row says under its label. `fallback` is used for a kind with no line of its own, and when the fields give none. */
export function entrySubtitle(e: VaultEntryInfo, fallback = ""): string {
    const f = e.fields;
    const kindLabel = vaultKind(e.kind)?.label;
    let line = "";
    switch (e.kind) {
        case "login":
        case "passkey":
            line = join([f.username, host(f.site)]);
            break;
        case "api-key":
            line = join([f.service, f.env_name]);
            break;
        case "card":
            line = join([CARD_BRANDS[f.brand ?? ""], f.owner, cardExpiry(f.expires)]);
            break;
        case "bank-account":
            line = join([f.bank, f.owner]);
            break;
        case "ssn":
        case "itin":
        case "tin":
        case "ein":
        case "date-of-birth":
            line = join([f.owner, kindLabel]);
            break;
        case "passport":
        case "drivers-licence":
        case "other-id":
            line = join([f.owner, f.issuer]);
            break;
        case "note":
            line = kindLabel ?? "";
            break;
    }
    return line || fallback;
}
