// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault's small text helpers: how an agent's own words are cut where they are shown, a site's host name and a
// countdown's clock. Text only, with no component and no stylesheet, so a file that needs one of them loads
// nothing else. The cut text as an element with its tooltip is `Clipped` (vault-use-question.tsx).

/** Longest an agent's own words are shown in a question (its name, an entry's
 *  label, its reason), so they can't push the answers out of view or pass for
 *  AgentMux's own wording. The whole text is in the tooltip. */
export const CLIP = { name: 40, label: 60, reason: 240, agent_reason: 140, secret: 90, about: 400 } as const;

/** `text` cut to `max` characters, with an ellipsis when it was longer. */
export function clip(text: string, max: number): string {
    const chars = Array.from(text);
    return chars.length <= max ? text : `${chars.slice(0, max - 1).join("").trimEnd()}…`;
}

/** `text` cut to `max` characters in the middle, keeping its start and its end, with an ellipsis. */
export function clipMiddle(text: string, max: number): string {
    const chars = Array.from(text);
    if (chars.length <= max) return text;
    const head = Math.ceil((max - 1) / 3);
    const tail = max - 1 - head;
    return `${chars.slice(0, head).join("")}…${chars.slice(chars.length - tail).join("")}`;
}

/** The host name of an origin, for the "Always on" button. */
export function siteOf(origin: string): string {
    try {
        return new URL(origin).host || origin;
    } catch {
        return origin;
    }
}

/** A host cut to about `max` characters where room is short, as on a button: at its LEFT and by whole labels, keeping at
 *  least the last four, so the domain at its end is never cut. */
export function hostShown(host: string, max = 80): string {
    if (host.length <= max) return host;
    const labels = host.split(".");
    let from = Math.max(labels.length - 4, 0);
    while (from > 0 && labels.slice(from - 1).join(".").length < max) from--;
    return from === 0 ? host : `…${labels.slice(from).join(".")}`;
}

/** Longest a path is shown after a site's host, and longest a text that is no address. */
const SHOWN_PATH = 40;
const SHOWN_OTHER = 300;

/** An address as a person reads it before answering: the host always whole, so the domain at its end can't be cut off,
 *  and as the browser reads it (another alphabet as punycode, no user name in front), with a scheme only if one was
 *  written, and a long path cut at its end. */
export function siteShown(value: string): string {
    const written = value.replace(/\p{Cf}/gu, "").trim();
    const scheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(written);
    let url: URL | null = null;
    try {
        url = new URL(scheme ? written : `https://${written}`);
    } catch {
        // Not an address: shown as the text it is.
    }
    if (!url?.host) return clipMiddle(written, SHOWN_OTHER);
    const rest = `${url.pathname === "/" ? "" : url.pathname}${url.search}${url.hash}`;
    return `${scheme ? `${url.protocol}//` : ""}${url.host}${clip(rest, SHOWN_PATH)}`;
}

/** `m:ss` of `seconds`. */
export function clock(seconds: number): string {
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}
