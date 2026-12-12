// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A device-code sign-in (Copilot, Grok, Codex on a machine with no browser) has a page and a code to enter there.
// The code travels with the link as its `user_code` query, as the desktop host and srv already hand it to the page
// they open, so the sign-in link the panel keeps is one string and the panel reads the code off it.

const USER_CODE = "user_code";

/** `url` with `code` as its `user_code` query, unless it has one already or there is no code. */
export function withUserCode(url: string, code: string | undefined): string {
    if (!code || url.includes(`${USER_CODE}=`)) return url;
    const sep = url.includes("?") ? "&" : "?";
    return `${url}${sep}${USER_CODE}=${encodeURIComponent(code)}`;
}

/** The device code a sign-in link carries, or undefined for a link that has none. */
export function userCodeOf(url: string | null | undefined): string | undefined {
    if (!url) return undefined;
    try {
        const code = new URL(url).searchParams.get(USER_CODE)?.trim();
        return code ? code : undefined;
    } catch {
        return undefined;
    }
}
