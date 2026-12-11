// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the Vault can hold, for the pane's forms
// (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.2).
// srv's catalog (crates/srv-core/src/backend/vault/kinds.rs) is the source: it
// refuses a part or field a kind doesn't have, and vault-kinds.test.ts checks
// this list names the same kinds, parts and fields.

import type { PaneSections } from "@/app/store/pane-sections";
import type { VaultSection } from "@/types/rpc/VaultSection";

export type VaultPaneSection = VaultSection | "kept" | "activity" | "archived";

export interface VaultInput {
    name: string;
    label: string;
    /** Shown in the empty input. */
    placeholder?: string;
    /** A longer text: a textarea. */
    multiline?: boolean;
    /** Set by srv (an HTTP sign-in's proxy; a login's realm is filled in at first use): shown with the entry, kept on
     *  save, and not among the form's main rows (the realm has its own, under Advanced). */
    kept?: boolean;
    /** A browser profile, chosen from a list: whose tabs may use a login. */
    profile?: boolean;
    /** Not typed or shown: srv still reads it (a card's older single expiry). */
    legacy?: boolean;
    /** An on/off switch, saved as "yes" or left out. */
    toggle?: boolean;
}

export interface VaultKind {
    name: string;
    label: string;
    section: VaultSection;
    /** Secret: typed hidden, sealed by srv, never shown back. */
    parts: VaultInput[];
    /** Plain: shown in the pane. */
    fields: VaultInput[];
}

const OWNER: VaultInput = { name: "owner", label: "Whose", placeholder: "e.g. Alex Doe" };
const NOTES: VaultInput = { name: "notes", label: "Notes", multiline: true };
/** A plain date srv reminds the person of (spec §15.2 of SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md). */
const EXPIRES: VaultInput = { name: "expires", label: "Expires", placeholder: "YYYY-MM-DD" };
const ID_FIELDS: VaultInput[] = [
    OWNER,
    { name: "issuer", label: "Issued by", placeholder: "Country or state" },
    EXPIRES,
    NOTES,
];
const value = (label: string, placeholder?: string): VaultInput[] => [{ name: "value", label, placeholder }];

export const VAULT_KINDS: VaultKind[] = [
    { name: "ssn", label: "Social Security number", section: "personal", parts: value("Number", "123-45-6789"), fields: [OWNER, NOTES] },
    { name: "itin", label: "ITIN", section: "personal", parts: value("Number"), fields: [OWNER, NOTES] },
    { name: "tin", label: "Taxpayer ID", section: "personal", parts: value("Number"), fields: [OWNER, NOTES] },
    { name: "ein", label: "EIN", section: "personal", parts: value("Number", "12-3456789"), fields: [OWNER, NOTES] },
    { name: "date-of-birth", label: "Date of birth", section: "personal", parts: value("Date", "YYYY-MM-DD"), fields: [OWNER, NOTES] },
    { name: "passport", label: "Passport", section: "personal", parts: value("Passport number"), fields: ID_FIELDS },
    { name: "drivers-licence", label: "Driver's licence", section: "personal", parts: value("Licence number"), fields: ID_FIELDS },
    { name: "other-id", label: "Other ID number", section: "personal", parts: value("Number"), fields: ID_FIELDS },
    {
        name: "card",
        label: "Payment card",
        section: "cards",
        parts: [
            { name: "number", label: "Card number", placeholder: "1234 5678 9012 3456" },
            // The form draws these two as a month and a year choice; srv keeps them apart (card.rs).
            { name: "exp_month", label: "Expiry month" },
            { name: "exp_year", label: "Expiry year" },
            { name: "expiry", label: "Expiry (as first saved)", legacy: true },
            { name: "cvc", label: "Security code" },
            { name: "name", label: "Name on card" },
            { name: "zip", label: "Billing ZIP or postal code" },
        ],
        fields: [
            OWNER,
            // Worked out by srv from the number and the expiry on every save: shown, not typed.
            { name: "brand", label: "Brand", kept: true },
            { name: "default", label: "Default card", toggle: true },
            { name: "expires", label: "Expires", kept: true },
            NOTES,
        ],
    },
    {
        name: "bank-account",
        label: "Bank account",
        section: "cards",
        parts: [
            { name: "account", label: "Account number" },
            { name: "routing", label: "Routing number" },
        ],
        fields: [OWNER, { name: "bank", label: "Bank" }, NOTES],
    },
    {
        name: "api-key",
        label: "API key or token",
        section: "api-keys",
        parts: value("Key"),
        fields: [
            { name: "service", label: "Service", placeholder: "e.g. Stripe" },
            { name: "env_name", label: "Environment variable", placeholder: "e.g. STRIPE_API_KEY" },
            EXPIRES,
            NOTES,
        ],
    },
    {
        name: "login",
        label: "Login",
        section: "logins",
        parts: [
            { name: "password", label: "Password" },
            { name: "totp", label: "One-time code seed", placeholder: "otpauth:// or base32" },
        ],
        fields: [
            { name: "site", label: "Site", placeholder: "https://example.com" },
            { name: "username", label: "Username" },
            // Whose tabs may use it (spec §9 of SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md).
            { name: "profile", label: "Browser profile", profile: true },
            { name: "realm", label: "Realm", kept: true },
            { name: "proxy", label: "Proxy", kept: true },
            // Further exact https origins the login is also used on (an agent proposes them, the person accepts each).
            { name: "also_sites", label: "Also used on", kept: true },
            EXPIRES,
            NOTES,
        ],
    },
    { name: "note", label: "Secret note", section: "notes", parts: [{ name: "text", label: "Text", multiline: true }], fields: [EXPIRES] },
];

export const SECTION_LABELS: Record<VaultPaneSection, string> = {
    personal: "Personal data",
    cards: "Cards and banks",
    "api-keys": "API keys",
    logins: "Logins",
    notes: "Notes",
    kept: "Kept by AgentMux",
    activity: "Activity",
    archived: "Recently archived",
};

export function isVaultPaneSection(v: unknown): v is VaultPaneSection {
    return typeof v === "string" && Object.prototype.hasOwnProperty.call(SECTION_LABELS, v);
}

/** The sections of the Vault's list, in its order, as its manifest declares them (pane-sections.ts). */
export const VAULT_SECTIONS: PaneSections<VaultPaneSection> = {
    default: "personal",
    items: [
        { id: "personal", label: SECTION_LABELS.personal, icon: "id-card" },
        { id: "cards", label: SECTION_LABELS.cards, icon: "credit-card" },
        { id: "api-keys", label: SECTION_LABELS["api-keys"], icon: "key" },
        { id: "logins", label: SECTION_LABELS.logins, icon: "right-to-bracket" },
        { id: "notes", label: SECTION_LABELS.notes, icon: "note-sticky" },
        { id: "kept", label: SECTION_LABELS.kept, icon: "box-archive" },
        { id: "activity", label: SECTION_LABELS.activity, icon: "list-check" },
    ],
};

export function vaultKind(name: string): VaultKind | undefined {
    return VAULT_KINDS.find((k) => k.name === name);
}

export function kindsIn(section: VaultSection): VaultKind[] {
    return VAULT_KINDS.filter((k) => k.section === section);
}
