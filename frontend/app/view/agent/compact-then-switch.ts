// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Compact, then switch": a model that refused the conversation, or is too small for it, may take it once it is
 * compacted. Runs `/compact` in the pane, waits for the compaction boundary the harness reports, then moves the agent.
 * A long compaction is never cancelled for taking long: it ends only by reporting, or by its turn ending without a
 * boundary, or by never starting.
 */

/** How long the pane may take to start the compaction's turn (a compaction queued behind a running turn starts when that
 *  turn ends). A compaction that has started is waited for however long it runs: it ends when it reports, or when its
 *  turn ends without reporting. */
export const COMPACT_START_MS = 2 * 60 * 1000;

export interface CompactThenSwitchDeps {
    /** Starts `/compact` in the pane. */
    compact: () => Promise<void> | void;
    /** The pane's last compaction boundary (ms), or null: it moves forward when a compaction finishes. */
    boundaryAt: () => number | null;
    /** Whether the pane has a turn in flight. A compaction that failed, or that the person interrupted, ends its turn with no boundary. */
    turnBusy: () => boolean;
    /** Moves the agent to the model once the conversation is compacted. */
    switchTo: () => Promise<void>;
    /** A test passes its own clock. */
    wait?: (ms: number) => Promise<void>;
    now?: () => number;
    pollMs?: number;
    startMs?: number;
    /** How many polls in a row the pane must be idle, after it was busy, before the compaction is called ended without a boundary. */
    idlePolls?: number;
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** Resolves once the agent is switched; rejects with the reason when the compaction does not start, ends without a boundary, or the switch fails. */
export async function compactThenSwitch(deps: CompactThenSwitchDeps): Promise<void> {
    const { wait = sleep, now = Date.now, pollMs = 500, startMs = COMPACT_START_MS, idlePolls = 3 } = deps;
    const before = deps.boundaryAt();
    // The compaction is done when the boundary has moved forward from where it was when it was asked for.
    const compacted = () => {
        const at = deps.boundaryAt();
        return at != null && (before == null || at > before);
    };
    await deps.compact();
    const startDeadline = now() + startMs;
    let sawTurn = false;
    let idle = 0;
    while (!compacted()) {
        if (!sawTurn && now() >= startDeadline) throw new Error("The compaction did not start; the model was not changed.");
        // The turn that ran `/compact` has ended and no boundary came (it failed, or it was interrupted): stop
        // waiting, or a later compaction of any kind would switch the model after the operation was over.
        if (deps.turnBusy()) {
            sawTurn = true;
            idle = 0;
        } else if (sawTurn && ++idle >= idlePolls) {
            throw new Error("The compaction did not finish; the model was not changed.");
        }
        await wait(pollMs);
    }
    await deps.switchTo();
}
