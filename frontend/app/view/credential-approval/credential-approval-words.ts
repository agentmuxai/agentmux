// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The longest realm or site the window shows; the server chose the realm, so it is bounded. */
import { t } from "@/app/i18n/i18n";

const SHOWN_MAX = 80;

/**
 * Server-chosen text as one plain, bounded line: no control or format characters (direction overrides and isolates,
 * zero-width characters), no line or paragraph separators, so it can't hide itself or reorder the sentence around it.
 */
export function plainText(text: string, max: number = SHOWN_MAX): string {
    return Array.from(text.replace(/[\p{Cc}\p{Cf}\u2028\u2029]/gu, ""))
        .slice(0, max)
        .join("");
}

/** What the saved sign-in question asks, and what its buttons say. */
export type ApprovalWords = {
    /** The site and the realm as the window shows them (filtered and bounded). */
    origin: string;
    realm: string;
    /** The origin, and the realm when there is one, as one line. */
    siteLine: string;
    title: string;
    /** The first paragraph: whose box this is and what is about to be typed into it. */
    body: string;
    /** Said under the first paragraph, when there is more the person should know. */
    note: string;
    allow: string;
    deny: string;
};

type Asked = {
    origin: string;
    realm: string;
    isProxy: boolean;
    maskedUsername: string;
    /** The login that names no realm yet is answering the first prompt it meets. */
    firstUse: boolean;
};

/**
 * The window's words. A first use names the box as the browser's own sign-in box for the site's realm (not the page, so
 * a page can't pass its own form off as it), and offers "Allow once" and "Deny" only: the realm is remembered on the
 * login only if the site accepts it, and there is no "Always" for a login that has never answered this prompt before.
 */
export function approvalWords(a: Asked): ApprovalWords {
    const who = plainText(a.maskedUsername, 40) || t("credentialApproval.thisAccount");
    const origin = plainText(a.origin);
    const shownRealm = plainText(a.realm);
    const named = origin || t("credentialApproval.thisSite");
    const siteLine = shownRealm ? t("credentialApproval.siteSays", { site: named, realm: shownRealm }) : named;
    if (a.firstUse && !a.isProxy) {
        const site = origin || t("credentialApproval.thisSiteInline");
        const realm = shownRealm ? t("credentialApproval.realmOnSite", { realm: shownRealm, site }) : site;
        return {
            origin,
            realm: shownRealm,
            siteLine,
            title: t("credentialApproval.firstUseTitle"),
            body: t("credentialApproval.firstUseBody", { where: realm, who }),
            note: t("credentialApproval.firstUseNote"),
            allow: t("vault.use.allowOnce"),
            deny: t("vault.use.deny"),
        };
    }
    return {
        origin,
        realm: shownRealm,
        siteLine,
        title: a.isProxy ? t("credentialApproval.proxyTitle") : t("credentialApproval.title"),
        body: t("credentialApproval.body", { who }),
        note: "",
        allow: t("jobs.approval.approve"),
        deny: t("vault.use.deny"),
    };
}
