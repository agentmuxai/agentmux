// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The icon each kind of entry wears on its row's chip (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md
// §4.3). Its colour is the section's (`--vault-type` in vault-view.scss): five hues for thirteen kinds on purpose, so the icon, not a
// new hue, tells the kinds of a section apart and the hues stay clear of the status colours.

import { VAULT_KINDS } from "./vault-kinds";

/** Font Awesome solid names, by kind name (srv's catalog, vault-kinds.ts). */
export const KIND_ICONS: Record<string, string> = {
    ssn: "id-card",
    itin: "hashtag",
    tin: "hashtag",
    ein: "hashtag",
    "date-of-birth": "cake-candles",
    passport: "passport",
    "drivers-licence": "address-card",
    "other-id": "id-card",
    card: "credit-card",
    "bank-account": "building-columns",
    "api-key": "key",
    login: "right-to-bracket",
    passkey: "fingerprint",
    note: "note-sticky",
};

/** The icon for a kind; a kind this build does not know wears a key, so a newer srv's kind still shows a chip. */
export function kindIcon(kind: string): string {
    return KIND_ICONS[kind] ?? "key";
}

/** Every kind the pane can make has an icon (the test holds this to the catalog). */
export const KINDS_WITHOUT_ICON = (): string[] => VAULT_KINDS.map((k) => k.name).filter((n) => !(n in KIND_ICONS));
