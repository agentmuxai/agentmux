// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { isUsableTitle } from "./ambient-title";
import { META_OSC_TITLE, META_TITLE, META_TITLE_AT } from "./meta-keys";


/**
 * Shared precedence rule for an agent pane's "what's it doing" label.
 *
 * Two independent sources write to a block's meta:
 *   - `term:ambient_summary` — Haiku-derived, per-turn paraphrase (Ambient
 *     Model Call gateway; see useAgentActivitySummary.ts).
 *   - `term:osc_title` — free, CLI-emitted OSC window-title topic, no LLM
 *     call of our own (see useBlockActivity.ts / termosc.ts).
 *
 * These used to share one meta key (`term:activity`) with no ownership
 * protocol — last write won, regardless of which source was actually more
 * current. This is the single place both readers (agent-model.ts,
 * swarm-model.ts) resolve precedence, so it can't drift between them again.
 * See docs/specs/SPEC_AMBIENT_MODEL_CALLS_FRAMEWORK_2026_07_03.md §3.4.
 */
export function readActivitySummary(meta: Record<string, unknown> | undefined, now: number = Date.now()): string | undefined {
    const ambient = meta?.[META_TITLE] as string | undefined;
    // A stored value that is about the ABSENCE of a title (`(none yet)`, the title
    // prompt's own placeholder echoed back and stored by an older build) is not shown:
    // it falls through to the OSC title, or to nothing. See ambient-title.ts.
    // Nor is a title that was last judged more than a day ago: only a human message
    // re-judges one, so an agent driven by jekts keeps its first title for as long as
    // it runs ("Cut release 0.60.72" over eight days of later releases).
    if (ambient && isUsableTitle(ambient) && !titleOutlivedDisplay(meta, now)) return ambient;
    const oscTitle = meta?.[META_OSC_TITLE] as string | undefined;
    if (oscTitle && oscTitle.length > 0) return oscTitle;
    return undefined;
}

/** A title last judged longer ago than this is no longer shown as what the agent is doing. */
export const TITLE_SHOWN_MAX_MS = 24 * 60 * 60_000;

/** Whether the title's own stamp (`term:ambient_summary_at`, when it was last judged) is older than
 *  [`TITLE_SHOWN_MAX_MS`]. No stamp, or a zero one (`markTitleStale` writes 0 so the next message
 *  judges it afresh), means no known age: the title is shown, as before. */
function titleOutlivedDisplay(meta: Record<string, unknown> | undefined, now: number): boolean {
    const at = meta?.[META_TITLE_AT];
    return typeof at === "number" && Number.isFinite(at) && at > 0 && now - at > TITLE_SHOWN_MAX_MS;
}

/**
 * The line the Swarm row shows for an agent, and the line a pane tab's tooltip
 * shows: ONE function so the two can never disagree. `null` when there is nothing
 * usable (the swarm hides the line; the tooltip shows just the agent's name).
 */
export function readSwarmSummary(meta: Record<string, unknown> | undefined, now: number = Date.now()): string | null {
    return readActivitySummary(meta, now)?.trim() || null;
}
