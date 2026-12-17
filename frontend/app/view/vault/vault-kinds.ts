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
import { t } from "@/app/i18n/i18n";

export type VaultPaneSection = VaultSection | "kept" | "activity" | "archived" | "review";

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
    /** Made by the browser or an import, never typed in a form: the pane does not offer to make one. */
    madeByBrowser?: boolean;
}

const OWNER: VaultInput = {
    name: "owner",
    get label() { return t("vaultKinds.owner"); },
    get placeholder() { return t("vaultKinds.ownerExample"); },
};
const NOTES: VaultInput = { name: "notes", get label() { return t("accountForm.label.notes"); }, multiline: true };
/** A plain date srv reminds the person of (spec §15.2 of SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md). */
const EXPIRES: VaultInput = { name: "expires", get label() { return t("vaultKinds.expires"); }, placeholder: "YYYY-MM-DD" };
const ID_FIELDS: VaultInput[] = [
    OWNER,
    { name: "issuer", get label() { return t("vaultKinds.issuedBy"); }, get placeholder() { return t("vaultKinds.countryOrState"); } },
    EXPIRES,
    NOTES,
];
const value = (label: () => string, placeholder?: string): VaultInput[] => [{ name: "value", get label() { return label(); }, placeholder }];

export const VAULT_KINDS: VaultKind[] = [
    { name: "ssn", get label() { return t("vaultKinds.kind.ssn"); }, section: "personal", parts: value(() => t("vaultKinds.number"), "123-45-6789"), fields: [OWNER, NOTES] },
    { name: "itin", label: "ITIN", section: "personal", parts: value(() => t("vaultKinds.number")), fields: [OWNER, NOTES] },
    { name: "tin", get label() { return t("vaultKinds.kind.tin"); }, section: "personal", parts: value(() => t("vaultKinds.number")), fields: [OWNER, NOTES] },
    { name: "ein", label: "EIN", section: "personal", parts: value(() => t("vaultKinds.number"), "12-3456789"), fields: [OWNER, NOTES] },
    { name: "date-of-birth", get label() { return t("vaultKinds.kind.dateOfBirth"); }, section: "personal", parts: value(() => t("vaultKinds.date"), "YYYY-MM-DD"), fields: [OWNER, NOTES] },
    { name: "passport", get label() { return t("vaultKinds.kind.passport"); }, section: "personal", parts: value(() => t("vaultKinds.passportNumber")), fields: ID_FIELDS },
    { name: "drivers-licence", get label() { return t("vaultKinds.kind.driversLicence"); }, section: "personal", parts: value(() => t("vaultKinds.licenceNumber")), fields: ID_FIELDS },
    { name: "other-id", get label() { return t("vaultKinds.kind.otherId"); }, section: "personal", parts: value(() => t("vaultKinds.number")), fields: ID_FIELDS },
    {
        name: "card",
        get label() { return t("vaultKinds.kind.card"); },
        section: "cards",
        parts: [
            { name: "number", get label() { return t("vault.useCard.number"); }, placeholder: "1234 5678 9012 3456" },
            // The form draws these two as a month and a year choice; srv keeps them apart (card.rs).
            { name: "exp_month", get label() { return t("vault.form.expiryMonth"); } },
            { name: "exp_year", get label() { return t("vault.form.expiryYear"); } },
            { name: "expiry", get label() { return t("vaultKinds.expiryFirstSaved"); }, legacy: true },
            { name: "cvc", get label() { return t("vaultKinds.securityCode"); } },
            { name: "name", get label() { return t("vault.useCard.name"); } },
            { name: "zip", get label() { return t("vaultKinds.billingZip"); } },
        ],
        fields: [
            OWNER,
            // Worked out by srv from the number and the expiry on every save: shown, not typed.
            { name: "brand", get label() { return t("vaultKinds.brand"); }, kept: true },
            { name: "default", get label() { return t("vaultKinds.defaultCard"); }, toggle: true },
            { name: "expires", get label() { return t("vaultKinds.expires"); }, kept: true },
            NOTES,
        ],
    },
    {
        name: "bank-account",
        get label() { return t("vaultKinds.kind.bankAccount"); },
        section: "cards",
        parts: [
            { name: "account", get label() { return t("vaultKinds.accountNumber"); } },
            { name: "routing", get label() { return t("vaultKinds.routingNumber"); } },
        ],
        fields: [OWNER, { name: "bank", get label() { return t("vaultKinds.bank"); } }, NOTES],
    },
    {
        name: "api-key",
        get label() { return t("vaultKinds.kind.apiKey"); },
        section: "api-keys",
        parts: value(() => t("accountsTab.field.key")),
        fields: [
            { name: "service", get label() { return t("vaultKinds.service"); }, get placeholder() { return t("vaultKinds.serviceExample"); } },
            { name: "env_name", get label() { return t("accountForm.backend.env"); }, get placeholder() { return t("vaultKinds.example", { value: "STRIPE_API_KEY" }); } },
            EXPIRES,
            NOTES,
        ],
    },
    {
        name: "login",
        get label() { return t("vaultKinds.kind.login"); },
        section: "logins",
        parts: [
            { name: "password", get label() { return t("browserAuth.password"); } },
            { name: "totp", get label() { return t("vaultKinds.totp"); }, get placeholder() { return t("vaultKinds.totpExample"); } },
        ],
        fields: [
            { name: "site", get label() { return t("settingsGrants.siteAria"); }, placeholder: "https://example.com" },
            { name: "username", get label() { return t("browserAuth.username"); } },
            // Whose tabs may use it (spec §9 of SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md).
            { name: "profile", get label() { return t("browserBadge.profile"); }, profile: true },
            { name: "realm", get label() { return t("vault.form.realm"); }, kept: true },
            { name: "proxy", get label() { return t("settings.browser.remembered.proxy"); }, kept: true },
            // Further exact https origins the login is also used on (an agent proposes them, the person accepts each).
            { name: "also_sites", get label() { return t("vault.form.alsoSites"); }, kept: true },
            EXPIRES,
            NOTES,
        ],
    },
    {
        // One credential: made when a page registers a passkey in an agent's pane, or by an import. Its key is never shown.
        name: "passkey",
        get label() { return t("vaultKinds.kind.passkey"); },
        section: "logins",
        madeByBrowser: true,
        parts: [{ name: "private_key", get label() { return t("vaultKinds.passkey.key"); }, legacy: true }],
        fields: [
            { name: "site", get label() { return t("settingsGrants.siteAria"); }, placeholder: "https://example.com", kept: true },
            { name: "username", get label() { return t("browserAuth.username"); } },
            { name: "display_name", get label() { return t("vaultKinds.passkey.displayName"); } },
            { name: "profile", get label() { return t("browserBadge.profile"); }, profile: true },
            { name: "rp_id", get label() { return t("vaultKinds.passkey.rpId"); }, kept: true },
            { name: "credential_id", get label() { return t("vaultKinds.passkey.credentialId"); }, kept: true },
            { name: "user_handle", get label() { return t("vaultKinds.passkey.userHandle"); }, kept: true },
            { name: "sign_count", get label() { return t("vaultKinds.passkey.signCount"); }, kept: true },
            { name: "resident", get label() { return t("vaultKinds.passkey.resident"); }, kept: true },
            { name: "backup_eligible", get label() { return t("vaultKinds.passkey.backupEligible"); }, kept: true },
            { name: "backup_state", get label() { return t("vaultKinds.passkey.backupState"); }, kept: true },
            NOTES,
        ],
    },
    { name: "note", get label() { return t("vaultKinds.kind.note"); }, section: "notes", parts: [{ name: "text", get label() { return t("infoCard.kind.text"); }, multiline: true }], fields: [EXPIRES] },
];

export const SECTION_LABELS: Record<VaultPaneSection, string> = {
    get personal() { return t("deeplinks.places.vault.personal"); },
    get cards() { return t("deeplinks.places.vault.cards"); },
    get "api-keys"() { return t("deeplinks.places.vault.api-keys"); },
    get logins() { return t("deeplinks.places.vault.logins"); },
    get notes() { return t("deeplinks.places.vault.notes"); },
    get kept() { return t("deeplinks.places.vault.kept"); },
    get activity() { return t("deeplinks.places.vault.activity"); },
    get archived() { return t("vaultKinds.archived"); },
    get review() { return t("vaultKinds.review"); },
};

export function isVaultPaneSection(v: unknown): v is VaultPaneSection {
    return typeof v === "string" && Object.prototype.hasOwnProperty.call(SECTION_LABELS, v);
}

/** The sections of the Vault's list, in its order, as its manifest declares them (pane-sections.ts). */
export const VAULT_SECTIONS: PaneSections<VaultPaneSection> = {
    default: "personal",
    items: [
        { id: "personal", get label() { return SECTION_LABELS.personal; }, icon: "id-card" },
        { id: "cards", get label() { return SECTION_LABELS.cards; }, icon: "credit-card" },
        { id: "api-keys", get label() { return SECTION_LABELS["api-keys"]; }, icon: "key" },
        { id: "logins", get label() { return SECTION_LABELS.logins; }, icon: "right-to-bracket" },
        { id: "notes", get label() { return SECTION_LABELS.notes; }, icon: "note-sticky" },
        { id: "kept", get label() { return SECTION_LABELS.kept; }, icon: "box-archive" },
        { id: "activity", get label() { return SECTION_LABELS.activity; }, icon: "list-check" },
        { id: "review", get label() { return SECTION_LABELS.review; }, icon: "clipboard-check" },
    ],
};

export function vaultKind(name: string): VaultKind | undefined {
    return VAULT_KINDS.find((k) => k.name === name);
}

export function kindsIn(section: VaultSection): VaultKind[] {
    return VAULT_KINDS.filter((k) => k.section === section && !k.madeByBrowser);
}
