// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What the Pollination tab (Mind → Pollination) shows of an offer, as plain functions of the answer of
// `agent:memory:pollination` (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §7).
// The tables hold the words as dictionary keys written out, so the key-usage test finds each one.

import type { PillTone } from "@/app/element/ui";

/** An offer between two agents, as srv names its fields (storage/pollination_offers.rs `Offer`, with both agents' names). */
export interface OfferRow {
    id: string;
    source_agent: string;
    source_name: string;
    receiver_agent: string;
    receiver_name: string;
    source_note: string;
    kind: string;
    intent: string;
    reason: string;
    text: string;
    state: string;
    outcome_reason: string;
    receipt: string;
    receiver_dream_id: string;
    receiver_op_id: string;
    pointer_dream_id: string;
    pointer_op_id: string;
    created_at_ms: number;
    decided_at_ms: number;
    expires_at_ms: number;
}

interface Named {
    id: string;
    labelKey: string;
}

export interface StateName extends Named {
    tone: PillTone;
}

/** An offer's states, as srv names them (storage/pollination_offers.rs `state`). */
export const STATES: readonly StateName[] = [
    { id: "offered", labelKey: "memory.pollination.state.offered", tone: "accent" },
    { id: "accepted", labelKey: "memory.pollination.state.accepted", tone: "ok" },
    { id: "merged", labelKey: "memory.pollination.state.merged", tone: "ok" },
    { id: "declined", labelKey: "memory.pollination.state.declined", tone: "warn" },
    { id: "expired", labelKey: "memory.pollination.state.expired", tone: "neutral" },
    { id: "withdrawn", labelKey: "memory.pollination.state.withdrawn", tone: "neutral" },
    { id: "undone", labelKey: "memory.pollination.state.undone", tone: "neutral" },
];

/** What the source meant to do with the note (storage/pollination_offers.rs `intent`). */
export const INTENTS: readonly Named[] = [
    { id: "share", labelKey: "memory.pollination.intent.share" },
    { id: "hand_over", labelKey: "memory.pollination.intent.handOver" },
];

const str = (v: unknown): string => (typeof v === "string" ? v : "");
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);

/** The offers an answer holds, in the order srv sent them (newest first). Anything that is not an offer with an id is left out. */
export function parseOffers(answer: unknown): OfferRow[] {
    const list = (answer as { offers?: unknown } | null | undefined)?.offers;
    if (!Array.isArray(list)) return [];
    const rows: OfferRow[] = [];
    for (const raw of list as Record<string, unknown>[]) {
        const id = str(raw?.id);
        if (!id) continue;
        rows.push({
            id,
            source_agent: str(raw.source_agent),
            source_name: str(raw.source_name) || str(raw.source_agent),
            receiver_agent: str(raw.receiver_agent),
            receiver_name: str(raw.receiver_name) || str(raw.receiver_agent),
            source_note: str(raw.source_note),
            kind: str(raw.kind),
            intent: str(raw.intent),
            reason: str(raw.reason),
            text: str(raw.text),
            state: str(raw.state),
            outcome_reason: str(raw.outcome_reason),
            receipt: str(raw.receipt),
            receiver_dream_id: str(raw.receiver_dream_id),
            receiver_op_id: str(raw.receiver_op_id),
            pointer_dream_id: str(raw.pointer_dream_id),
            pointer_op_id: str(raw.pointer_op_id),
            created_at_ms: num(raw.created_at_ms),
            decided_at_ms: num(raw.decided_at_ms),
            expires_at_ms: num(raw.expires_at_ms),
        });
    }
    return rows;
}

/** Whether the receiver's keep or merge can be undone from here: it was kept or merged by an operation of a pass of its own. */
export function canUndo(o: OfferRow): boolean {
    return (o.state === "accepted" || o.state === "merged") && o.receiver_dream_id !== "" && o.receiver_op_id !== "";
}

/** The receiver's note a kept or merged offer ended up in (the receipt is `file:hash`); empty when there is none. */
export function receiptFile(receipt: string): string {
    const at = receipt.lastIndexOf(":");
    return at > 0 ? receipt.slice(0, at) : "";
}

/** How many offers are open, kept (kept or merged), and declined; the rest ended some other way. */
export type Summary = {
    total: number;
    open: number;
    kept: number;
    declined: number;
};

export function summary(rows: readonly OfferRow[]): Summary {
    const count = (...states: string[]) => rows.filter((r) => states.includes(r.state)).length;
    return { total: rows.length, open: count("offered"), kept: count("accepted", "merged"), declined: count("declined") };
}

/** Whether the source holds a pointer in place of the fact: a hand over whose pointer was written. */
export function hasPointer(o: OfferRow): boolean {
    return o.pointer_op_id !== "";
}
