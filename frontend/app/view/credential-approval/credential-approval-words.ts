// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the credential-approval window asks, and what its buttons say. */
export type ApprovalWords = {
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
    const who = a.maskedUsername || "this account";
    if (a.firstUse && !a.isProxy) {
        const site = a.origin || "this site";
        const realm = a.realm ? `realm “${a.realm}” on ${site}` : site;
        return {
            title: "Use saved sign-in for the browser's sign-in box?",
            body: `This is the browser's own sign-in box for ${realm}, not part of the page. AgentMux has one saved sign-in for this site that names no realm yet: ${who}. The password is never shown to the agent controlling this pane.`,
            note: "If the site accepts it, AgentMux remembers this realm on that sign-in. Allow once asks again next time until then.",
            allow: "Allow once",
            deny: "Deny",
        };
    }
    return {
        title: a.isProxy ? "Use saved proxy credential?" : "Use saved sign-in?",
        body: `AgentMux has a saved credential for ${who}. Approve to sign in without exposing the password to the agent controlling this pane.`,
        note: "",
        allow: "Approve",
        deny: "Deny",
    };
}
