// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a log may hold of a web address: its scheme, host and port. Never its user info, path, query or fragment, and for an
 * Incognito tab nothing of it at all. The window's console goes to the host log, so every browser pane address logged here
 * goes through this. The host's and srv's side of it is `agentmux-common`'s `log_address`.
 */

/** Schemes named on their own. Anything else without a host is text typed into an address bar, whose first word could be what
 *  stands before its colon. */
const HOSTLESS = new Set(["about:", "blob:", "chrome:", "data:", "file:", "javascript:", "mailto:", "view-source:"]);

/** `identity` is the tab's `browser:identity`. */
export function logAddress(url: unknown, identity?: unknown): string {
    if (typeof identity === "string" && identity.startsWith("incognito:")) return "incognito";
    if (typeof url !== "string" || !url.trim()) return "";
    try {
        const parsed = new URL(url.trim());
        if (HOSTLESS.has(parsed.protocol)) return parsed.protocol;
        return parsed.host ? `${parsed.protocol}//${parsed.host}` : "(not an address)";
    } catch {
        return "(not an address)";
    }
}

/** A message with each address in it cut down the same way, for an error that names the page it is about. Of a message about
 *  an Incognito tab only an error code is kept: the rest can name a host without its scheme. */
export function logText(text: unknown, identity?: unknown): string {
    if (typeof text !== "string") return "";
    if (typeof identity === "string" && identity.startsWith("incognito:")) {
        const code = /\b(?:net::)?ERR_[A-Z0-9_]+\b/.exec(text)?.[0];
        return code ? `(incognito) ${code}` : "(incognito)";
    }
    return text.replace(/\b[a-z][a-z0-9+.-]*:\/\/\S+/gi, (address) => logAddress(address.replace(/[):,."']+$/, ""), identity));
}
