// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The "Save to Vault?" offer as srv writes it to a browser pane's
// `browser:signin_offer` meta, and the question it asks (browser-signin-offer.tsx);
// the saved sign-ins srv lists in `browser:signins` for the key button
// (browser-signin-key.tsx).

import { t } from "@/app/i18n/i18n";

export interface SigninOffer {
    id: string;
    origin: string;
    /** Masked, e.g. `al***`; empty when the page sent no user name. */
    user: string;
    /** The profile holds another password for this user. */
    update: boolean;
    /** Already kept in the Vault as the strip shows: the strip says so, and Undo puts it back. */
    saved: boolean;
    /** A password change (`update`) or sign-up that couldn't be confirmed: the person says what to keep. */
    unconfirmed?: boolean;
}

export function readSigninOffer(meta: Record<string, unknown> | undefined): SigninOffer | undefined {
    const v = meta?.["browser:signin_offer"] as Partial<SigninOffer> | null | undefined;
    return v && typeof v === "object" && typeof v.id === "string" && typeof v.origin === "string"
        ? { id: v.id, origin: v.origin, user: typeof v.user === "string" ? v.user : "", update: v.update === true, saved: v.saved === true, ...(v.unconfirmed === true ? { unconfirmed: true } : {}) }
        : undefined;
}

export function signinOfferQuestion(o: SigninOffer): string {
    // Each sentence twice, with and without the user name: a language puts the name where it belongs.
    const { origin, user } = o;
    if (o.unconfirmed && !o.update) {
        return user ? t("browser.signinOffer.accountUnsureUser", { origin, user }) : t("browser.signinOffer.accountUnsure", { origin });
    }
    if (o.unconfirmed) {
        return user ? t("browser.signinOffer.changeUnsureUser", { origin, user }) : t("browser.signinOffer.changeUnsure", { origin });
    }
    if (o.saved && o.update) return user ? t("browser.signinOffer.updatedUser", { origin, user }) : t("browser.signinOffer.updated", { origin });
    if (o.saved) return user ? t("browser.signinOffer.savedUser", { origin, user }) : t("browser.signinOffer.saved", { origin });
    if (o.update) return user ? t("browser.signinOffer.askUpdateUser", { origin, user }) : t("browser.signinOffer.askUpdate", { origin });
    return user ? t("browser.signinOffer.askSaveUser", { origin, user }) : t("browser.signinOffer.askSave", { origin });
}

/** A saved sign-in the page's form can take: never its password. */
export interface SavedSignin {
    entry: string;
    origin: string;
    /** Masked, e.g. `al***`; empty when it was saved without a user name. */
    user: string;
    /** Sent on a sign-up, with nothing to say the site took it: the person's to pick, never filled on its own. */
    unconfirmed?: boolean;
}

/** `label`, marked when the site was never seen to take the sign-in. */
const marked = (label: string, unconfirmed?: boolean): string => (unconfirmed ? t("browser.signins.notConfirmed", { label }) : label);

export function readSavedSignins(meta: Record<string, unknown> | undefined): SavedSignin[] {
    const v = meta?.["browser:signins"];
    if (!Array.isArray(v)) return [];
    return v.flatMap((s: Partial<SavedSignin> | null) =>
        s && typeof s.entry === "string" && typeof s.origin === "string"
            ? [{ entry: s.entry, origin: s.origin, user: typeof s.user === "string" ? s.user : "", ...(s.unconfirmed === true ? { unconfirmed: true } : {}) }]
            : []
    );
}

/** "Sign in as al***", naming the site too when the page has forms of more than one. */
export function savedSigninLabel(s: SavedSignin, all: SavedSignin[]): string {
    const { origin, user } = s;
    const label = all.some((o) => o.origin !== origin)
        ? user ? t("browser.signins.signInAsOn", { user, origin }) : t("browser.signins.signInOn", { origin })
        : user ? t("browser.signins.signInAs", { user }) : t("browser.signins.signIn");
    return marked(label, s.unconfirmed);
}

/** A field for a new password the person is in (§6.2), as srv writes `browser:signup`. */
export interface SignupOffer {
    origin: string;
}

export function readSignupOffer(meta: Record<string, unknown> | undefined): SignupOffer | undefined {
    const v = meta?.["browser:signup"] as Partial<SignupOffer> | null | undefined;
    return v && typeof v === "object" && typeof v.origin === "string" ? { origin: v.origin } : undefined;
}

export const strongPasswordLabel = (): string => t("browser.signins.strongPassword");

/** "<agent> is signing in", shown before a sign-in under the person's "Always" is typed. */
export interface SigninPending {
    id: string;
    agent: string;
    origin: string;
    /** Masked, e.g. `al***`. */
    user: string;
    /** `account`: an agent making a new account; `change`: an agent changing a saved password; otherwise signing in. */
    kind: "signin" | "account" | "change";
    deadlineMs: number;
}

export function readSigninPending(meta: Record<string, unknown> | undefined): SigninPending | undefined {
    const v = meta?.["browser:signin_pending"] as Record<string, unknown> | null | undefined;
    if (!v || typeof v !== "object") return undefined;
    const { id, agent, origin, user, deadline_ms } = v;
    if (typeof id !== "string" || typeof agent !== "string" || typeof origin !== "string" || typeof deadline_ms !== "number") return undefined;
    return { id, agent, origin, user: typeof user === "string" ? user : "", kind: v.kind === "account" || v.kind === "change" ? v.kind : "signin", deadlineMs: deadline_ms };
}

export function signinPendingText(p: SigninPending, nowMs: number): string {
    const left = Math.max(0, Math.ceil((p.deadlineMs - nowMs) / 1000));
    const { agent, origin, user } = p;
    if (p.kind === "account") return t("browser.signinPending.account", { agent, origin, left });
    if (p.kind === "change") return t("browser.signinPending.change", { agent, origin, left });
    return user
        ? t("browser.signinPending.signinUser", { agent, origin, user, left })
        : t("browser.signinPending.signin", { agent, origin, left });
}

/** The accessible name of the list of saved sign-ins under a login field. */
export const signinListLabel = (): string => t("browser.signins.listLabel");
export const managePasswordsLabel = (): string => t("browser.signins.managePasswords");

/** The list of saved sign-ins under a login field the person is in, as srv writes `browser:signin-list`
 *  (docs/specs/SPEC_VAULT_AUTOFILL_IN_BROWSER_PANE_2026_11_14.md §P2.3): masked user names, never a value. */
export interface SigninList {
    origin: string;
    role: "username" | "password" | "newpassword";
    rows: { entry: string; user: string; unconfirmed?: boolean }[];
    /** A strong password is offered: the only item, for a field for a new password. */
    strong: boolean;
    /** The selected item, by the keys; none until Up or Down. */
    cursor: number | null;
}

export function readSigninList(meta: Record<string, unknown> | undefined): SigninList | undefined {
    const v = meta?.["browser:signin-list"] as Record<string, unknown> | null | undefined;
    if (!v || typeof v !== "object" || typeof v.origin !== "string" || !Array.isArray(v.rows)) return undefined;
    const role = v.role === "password" || v.role === "newpassword" ? v.role : "username";
    const rows = v.rows.flatMap((r: { entry?: unknown; user?: unknown; unconfirmed?: unknown } | null) =>
        r && typeof r.entry === "string"
            ? [{ entry: r.entry, user: typeof r.user === "string" ? r.user : "", ...(r.unconfirmed === true ? { unconfirmed: true } : {}) }]
            : []
    );
    const strong = v.strong === true;
    if (!strong && rows.length === 0) return undefined;
    return { origin: v.origin, role, rows, strong, cursor: typeof v.cursor === "number" ? v.cursor : null };
}

/** What a row says: the masked user name, or that the sign-in has none. */
export function listRowLabel(row: { user: string; unconfirmed?: boolean }): string {
    return marked(row.user || t("browser.signins.noUserName"), row.unconfirmed);
}
