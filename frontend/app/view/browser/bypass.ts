// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Bypass in an agent-driven browser pane: which sites a grant covers
// (SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §4.2). srv decides; this is the
// same rule, so the header can show "paused" when the page leaves them.

/** The page's site (`https://example.com`), or undefined for a page with
 *  none (`about:blank`, `data:`). */
export function pageOrigin(url: string | undefined): string | undefined {
    if (!url) return undefined;
    try {
        const u = new URL(url);
        return u.protocol === "http:" || u.protocol === "https:" ? u.origin : undefined;
    } catch {
        return undefined;
    }
}

/** Is `url` on `origins`? Entries are in `allowed_origins` normal form:
 *  `https://example.com`, or `https://*.example.com` for the domain and its
 *  subdomains. A page with no site never is. */
export function originCovered(origins: string[], url: string | undefined): boolean {
    const target = pageOrigin(url);
    if (!target) return false;
    return origins.some((entry) => {
        if (entry === target) return true;
        const m = /^([a-z]+):\/\/\*\.(.+)$/.exec(entry);
        if (!m) return false;
        const [, scheme, rest] = m;
        if (!target.startsWith(`${scheme}://`)) return false;
        const host = target.slice(scheme.length + 3);
        return host === rest || host.endsWith(`.${rest}`);
    });
}

/** The durations the person can pick, in minutes (srv rounds anything else
 *  down to one of these). */
export const BYPASS_MINUTES = [15, 60, 240] as const;

export function minutesLabel(m: number): string {
    return m >= 60 ? `${m / 60} hour${m === 60 ? "" : "s"}` : `${m} min`;
}

/** Does a grant (or a request for one) carry the terminal power, either form? */
export function hasTerminalPower(powers: readonly string[] | undefined): boolean {
    return !!powers?.includes("terminal") || !!powers?.includes("terminal_ask");
}

/** Does the terminal power ask the person about each line? The stricter form wins when both are there. */
export function asksEachLine(powers: readonly string[] | undefined): boolean {
    return !!powers?.includes("terminal_ask");
}

/** Does a grant (or a request for one) carry the Enter and Space power? */
export function hasEnterSpacePower(powers: readonly string[] | undefined): boolean {
    return !!powers?.includes("enter_space");
}

/** Does a grant (or a request for one) carry the uploads power? */
export function hasUploadsPower(powers: readonly string[] | undefined): boolean {
    return !!powers?.includes("uploads");
}

/** A power beyond clicks, as a chip on the Auto-approve strip: a short name, and what it lets the agent do in full. */
export interface PowerChip {
    label: string;
    tip: string;
}

/** The powers beyond clicks a grant carries, one chip each, so the strip says them without a sentence. None for clicks alone. */
export function powerChips(powers: readonly string[] | undefined): PowerChip[] {
    const chips: PowerChip[] = [];
    if (asksEachLine(powers)) {
        chips.push({ label: "Terminal, asks", tip: "It types in the terminal, asking you before each line runs" });
    } else if (hasTerminalPower(powers)) {
        chips.push({ label: "Terminal", tip: "It runs commands in the terminal" });
    }
    if (hasEnterSpacePower(powers)) chips.push({ label: "Enter and Space", tip: "It presses Enter and Space, each as the click it is" });
    if (hasUploadsPower(powers)) chips.push({ label: "Uploads", tip: "It fills a file chooser the page opens, from files in its workspace" });
    return chips;
}

/** The longest a line is shown before "Show all": a longer one can't be run until it has been read in full. */
export const LINE_PREVIEW_CHARS = 300;

/** A site for display: its host, without the scheme. */
export function siteLabel(origin: string): string {
    return origin.replace(/^https:\/\//, "");
}

/** What the terminal power can't promise, said where it is granted (the
 *  request banner and Settings): the check for a password prompt between
 *  lines waits about 2.6 seconds, so a prompt that appears later can still
 *  get the next line typed into it. */
export const LATE_PROMPT_LIMIT =
    "Between lines the agent waits about 2.6 seconds and reads the screen for a password or code prompt before it types the next line, so a prompt that appears later (ssh to a slow host, say) can still get the next line typed into it. Run such a command yourself.";

/** The strip's time note: a standing grant has no clock. */
export function leftLabel(always: boolean | undefined, minutesLeft: number): string {
    return always ? "always, until you revoke it in Settings" : `${minutesLeft} min left`;
}
