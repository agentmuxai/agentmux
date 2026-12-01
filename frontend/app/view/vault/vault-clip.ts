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

/** `m:ss` of `seconds`. */
export function clock(seconds: number): string {
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}
