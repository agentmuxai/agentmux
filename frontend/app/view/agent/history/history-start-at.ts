// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Open this agent's history at that message": a request written on the reader's block meta
// (open-history-tab.ts) and applied, then cleared, by the reader (AgentHistoryView). A request on the meta
// is a one-shot: a reader reopened later starts at the end, as it always did.

/** Block-meta key of a pending request to scroll the reader to a position. */
export const HISTORY_AT_META_KEY = "agent:historyAt";

/** A position in the agent's record: a time, or a byte (the more exact), in a zone when it is not the current conversation. */
export interface HistoryAt {
    at_ms?: number;
    at_byte?: number;
    /** A transcript line: what is loaded ends before it. */
    at_line?: number;
    /** "before": land on the person's newest message before the position (the end, when none is given). */
    prompt?: "before";
    /** An archive's zone id, absent for the current conversation. */
    zone?: string;
    /** Distinguishes two requests for the same position, so the second is applied too. */
    n: number;
}

export function parseHistoryAt(value: unknown): HistoryAt | null {
    if (!value || typeof value !== "object") return null;
    const v = value as Record<string, unknown>;
    const num = (x: unknown): number | undefined => (typeof x === "number" && Number.isFinite(x) ? x : undefined);
    const at_ms = num(v.at_ms);
    const at_byte = num(v.at_byte);
    const at_line = num(v.at_line);
    const prompt = v.prompt === "before" ? "before" : undefined;
    if (at_ms === undefined && at_byte === undefined && at_line === undefined && !prompt) return null;
    return {
        ...(at_ms !== undefined ? { at_ms } : {}),
        ...(at_byte !== undefined ? { at_byte } : {}),
        ...(at_line !== undefined ? { at_line } : {}),
        ...(prompt ? { prompt } : {}),
        ...(typeof v.zone === "string" && v.zone ? { zone: v.zone } : {}),
        n: num(v.n) ?? 0,
    };
}

let openings = 0;

/** A click that looks something up before it opens History. Answers whether it is still the newest such click. */
export function startOpening(): () => boolean {
    const mine = ++openings;
    return () => mine === openings;
}

let lastN = 0;

/** The request to store for a position the Audit holds. The byte, when there is one, locates exactly; the time otherwise. */
export function makeHistoryAt(at: Omit<HistoryAt, "n">): HistoryAt {
    lastN = Math.max(Date.now(), lastN + 1);
    return { ...at, n: lastN };
}
