// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * When the pane asks for a new session title, and when it keeps the old one.
 *
 * The title used to be re-requested on every human message, which spent a model
 * call per turn and let the title wander between near-synonyms. The owner chose
 * the `muxterm` schedule (spec section 9, decision 5): with no usable title, ask
 * on every message until there is one; once there is one, re-evaluate after
 * human turns 2, 5 and 8, then every third (11, 14, ...). Whether a new title
 * replaces the old one (only if it is news, not a rewording of the same goal) is
 * decided where it is stored, in `crates/srv-core/src/ambient/title.rs`.
 *
 * The backend's empty-title recovery (activity_watcher.rs) covers the agents this
 * cannot: ones driven by jekts or tools, with no human message to trigger it.
 * docs/specs/SPEC_AMBIENT_SWARM_SUMMARY_HARDENING_2026_10_02.md section 5.6.
 */
import { META_TITLE_AT, META_TITLE_TURN } from "@/app/store/meta-keys";

/** Block meta key: human (non-hidden) messages submitted this session. Cleared at
 *  the session boundary with the title (useBlockActivity.ts). */
export const META_HUMAN_TURNS = "term:human_turns";

/** The count each block has reached in this app session. The block meta copy is
 *  what survives a restart, but it only updates after a server round trip, so two
 *  messages sent before it lands would both read the same value (ReAgent P2 on
 *  #4238). The local copy moves synchronously; the meta copy seeds it. */
const localTurns = new Map<string, number>();

/** Count a human message for `blockId` and return its 1-based turn number.
 *  `stored` is the block meta's `term:human_turns`, whatever it holds. */
export function nextHumanTurn(blockId: string, stored: unknown): number {
    const fromMeta = typeof stored === "number" && Number.isInteger(stored) && stored > 0 ? stored : 0;
    const next = Math.max(localTurns.get(blockId) ?? 0, fromMeta) + 1;
    localTurns.set(blockId, next);
    return next;
}

/** Forget a block's count: its session ended, and the next one starts at 1. */
export function resetHumanTurns(blockId: string): void {
    localTurns.delete(blockId);
}

/** Rewind a block's count to `to` (or delete if null/undefined): a turn failed to start. */
export function rewindHumanTurns(blockId: string, to: unknown): void {
    if (typeof to === "number" && Number.isInteger(to) && to > 0) {
        localTurns.set(blockId, to);
    } else {
        localTurns.delete(blockId);
    }
}

/** A title older than this many human messages is judged afresh (see `titleRequest`). */
export const TITLE_AGED_AFTER_TURNS = 9;
/** ...or older than this much time. */
export const TITLE_AGED_AFTER_MS = 2 * 60 * 60_000;

/**
 * Has the title outlived its goal? A title is written for the session's overall goal, which is
 * right for a worker on one task but not for a leader taking a stream of unrelated requests: the
 * four-hour title "Compare AWS Bedrock and OpenRouter pricing" outlived thirty messages on other
 * topics. Past about nine human messages, or two hours, since it was last judged (or after a
 * compaction, `markTitleStale`), it is judged afresh. A title with no stamp (stored by an older
 * build, or restored from a finished session) has no known age and counts as aged, so it is
 * judged once and stamped.
 */
export function isTitleAged(meta: Record<string, unknown> | undefined, turn: number, now: number): boolean {
    const at = meta?.[META_TITLE_AT];
    if (typeof at !== "number" || !Number.isFinite(at)) return true;
    if (now - at >= TITLE_AGED_AFTER_MS) return true;
    const judgedAt = meta?.[META_TITLE_TURN];
    return typeof judgedAt === "number" && turn - judgedAt >= TITLE_AGED_AFTER_TURNS;
}

/** Is human turn `n` (1-based) one where an existing title is re-evaluated? */
export function isReevaluationTurn(n: number): boolean {
    if (!Number.isInteger(n) || n < 2) return false;
    if (n === 2 || n === 5 || n === 8) return true;
    return n > 8 && (n - 8) % 3 === 0;
}

/** Should the pane ask for a title on human turn `n`? Always while there is no
 *  usable title (so a missing one is recovered at the next message); otherwise
 *  only on a re-evaluation turn. */
export function shouldRequestTitle(hasUsableTitle: boolean, n: number): boolean {
    return !hasUsableTitle || isReevaluationTurn(n);
}

/** What a human message asks of the title model: nothing, a check that the title still fits
 *  (`maintain`, the schedule above, which replies SKIP while it does), or a fresh judgement with
 *  no current title shown (`refresh`, for an aged title). */
type TitleRequest = "none" | "maintain" | "refresh";

export function titleRequest(hasUsableTitle: boolean, n: number, aged: boolean): TitleRequest {
    if (hasUsableTitle && aged) return "refresh";
    return shouldRequestTitle(hasUsableTitle, n) ? "maintain" : "none";
}
