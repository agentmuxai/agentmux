// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Split out of agent-view.tsx (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §3.5 step 7).

import { pinStillHolds } from "../virtualization/verbosity";
import { snapshot as layoutSnapshot } from "@/app/store/agent-pane-layout-store";
import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { getSettingsKeyAtom } from "@/app/store/global";
import { batch, createEffect, createMemo, createSignal, on, onCleanup, untrack, type Accessor } from "solid-js";
import {
    feedSize,
    LIVE_FEED_MAX_FINISHED_BYTES,
    liveFeedSupported,
    resolveLiveFeedTurns,
    sizeAtBudget,
    sizeOverLimits,
    visibleIdsOf,
} from "../../../agent-model/live-feed";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { readToolResult, type ToolResultLoader } from "../tool-result-loader";
import type { AgentAtoms } from "../../../agent-model/state";
import { userIsInteracting } from "../stream-scheduler";
import { withBodyHeights } from "../body-height-cache";

/**
 * How long a pane stays hidden before its held-open rows' results may leave
 * memory. The rows stay open; their text reads back when the pane is shown.
 */
export const HIDDEN_HELD_UNLOAD_MS = 30_000;
/** Loaded text allowed for the turn in flight, on top of the finished turns' budget. */
export const IN_FLIGHT_TEXT_BUDGET = 512 * 1024;
/** How often a pass runs while the pane is over its text budget. */
export const BUDGET_PASS_MS = 10_000;

/** `set` without the ids `holds` no longer finds in `present`; the same set when all of them hold. */
function prune(
    set: Set<string>,
    present: ReadonlySet<string>,
    holds: (id: string, present: ReadonlySet<string>) => boolean = (id, ids) => ids.has(id),
): Set<string> {
    let changed = false;
    const next = new Set<string>();
    for (const id of set) {
        if (holds(id, present)) next.add(id);
        else changed = true;
    }
    return changed ? next : set;
}

/** Reads one line of the pane's output, from generation `gen` only. */
const outputLineReader = (blockId: string) => (offset: number, gen: string) =>
    RpcApi.BlockfileReadRangeCommand(TabRpcClient, { block_id: blockId, filename: "output", offset, limit: 1, expect_gen: gen }, { timeout: 15_000 });

export function useLiveFeedRollOff(opts: {
    blockId: string;
    paneModel: AgentPaneModel;
    outputFormat: Accessor<string>;
    block: Accessor<Block | undefined>;
    agentAtoms: () => AgentAtoms;
    hidden: Accessor<boolean>;
    history: { historyOffset: Accessor<number> };
}) {
    const { paneModel, outputFormat, block, agentAtoms, hidden, history } = opts;
    // ---- The live feed (SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md §6.9) ----
    // The pane keeps the turn in flight plus the last K finished turns;
    // older ones roll off into History, which follows the transcript. Read
    // once at mount, like agent:turnscopedtail. Providers whose transcript
    // lacks the user's messages keep today's behaviour (`liveFeedSupported`).
    const liveFeedSetting = untrack(() => getSettingsKeyAtom("agent:livefeed")()) !== false;
    const liveFeedTurns = resolveLiveFeedTurns(untrack(() => getSettingsKeyAtom("agent:livefeedturns")()));
    const liveFeedOn = (): boolean =>
        liveFeedSetting && liveFeedSupported(outputFormat(), block()?.meta?.["controller"] as string | undefined);
    // Whether the reader follows the bottom — handed over by the document view.
    // Held in a signal so the backstop below re-runs when it's handed over.
    const [followingBottomSrc, setFollowingBottomSrc] = createSignal<Accessor<boolean>>(() => true);
    const followingBottom = (): boolean => followingBottomSrc()();
    const setFollowingBottom = (f: Accessor<boolean>): void => {
        setFollowingBottomSrc(() => f);
    };
    // Turns rolled off the front since mount, and the gap rows between kept turns.
    const [rolledOffTurns, setRolledOffTurns] = createSignal(0);
    const [gapsBefore, setGapsBefore] = createSignal<ReadonlySet<string>>(new Set());
    let rollOffDisposed = false;
    /** Hidden past HIDDEN_HELD_UNLOAD_MS: held rows' results may unload too. */
    let heldResultsUnloadable = false;
    onCleanup(() => {
        rollOffDisposed = true;
    });

    /** One roll-off pass: a single reducer command, planned on its current nodes. */
    const runRollOff = (): void => {
        if (rollOffDisposed) return;
        const [docState, setDocState] = agentAtoms().documentStateAtom;
        const pinnedIds = untrack(docState).pinnedNodes;
        // Collapsed tool results leave memory in the same idle pass; rows the
        // user pinned or that are held open keep theirs
        // (SPEC_AGENT_PANE_TOOL_RESULT_UNLOADING_2026_10_01.md §3.3), also with
        // the live feed off (#4126). A pane hidden past HIDDEN_HELD_UNLOAD_MS
        // lets held rows' results go too; the rows stay open and reload on show.
        const keepHeld = !heldResultsUnloadable;
        const unloadKeep = keepHeld ? new Set([...pinnedIds, ...untrack(docState).heldOpenNodes]) : new Set(pinnedIds);
        // The open bodies about to unload are measured together first: each row would otherwise read its own height
        // mid-update, a layout per row (body-height-cache.ts).
        withBodyHeights(
            typeof document === "undefined" ? null : document.querySelector(`[data-blockid="${opts.blockId}"]`),
            untrack(paneModel.document),
            unloadKeep,
            () => paneModel.dispatchDoc({ type: "UnloadToolResults", keepIds: unloadKeep })
        );
        if (!liveFeedOn()) return;
        const events = paneModel.dispatchDoc({
            type: "RollOff",
            keepTurns: liveFeedTurns,
            visibleIds: visibleIdsOf(layoutSnapshot(opts.blockId)),
            keepIds: pinnedIds,
            pinned: untrack(followingBottom),
        });
        const ev = events.find((e) => e.type === "turns-rolled-off");
        if (!ev || ev.type !== "turns-rolled-off") return;
        const present = new Set(untrack(paneModel.document).map((n) => n.id));
        batch(() => {
            setRolledOffTurns((n) => n + ev.prefixTurns);
            setGapsBefore((prev) => {
                const next = new Set<string>();
                for (const id of prev) if (present.has(id)) next.add(id);
                for (const id of ev.gapsBefore) next.add(id);
                return next;
            });
            // The view's own id sets must not keep ids that are gone.
            setDocState((prev) => {
                const collapsedNodes = prune(prev.collapsedNodes, present);
                const heldOpenNodes = prune(prev.heldOpenNodes, present);
                const pinnedNodes = prune(prev.pinnedNodes, present, pinStillHolds);
                return collapsedNodes === prev.collapsedNodes &&
                    heldOpenNodes === prev.heldOpenNodes &&
                    pinnedNodes === prev.pinnedNodes
                    ? prev
                    : { ...prev, collapsedNodes, heldOpenNodes, pinnedNodes };
            });
        });
        if (ev.blockedTurns > 0) {
            console.debug(`[live-feed] ${opts.blockId}: ${ev.blockedTurns} older turn(s) kept (not in the transcript)`);
        }
    };

    /**
     * Schedule a pass off the input path: when the browser is idle, stepping
     * aside while the user types, but never later than ROLL_OFF_DEADLINE_MS —
     * a deferred pass is re-queued, not dropped (§6.9).
     */
    const ROLL_OFF_DEADLINE_MS = 1_000;
    let rollOffQueued = false;
    const whenIdle = (cb: () => void, timeoutMs: number): void => {
        const ric = (globalThis as { requestIdleCallback?: (cb: () => void, o: { timeout: number }) => number })
            .requestIdleCallback;
        if (ric) ric(cb, { timeout: Math.max(1, timeoutMs) });
        else setTimeout(cb, Math.min(50, Math.max(0, timeoutMs)));
    };
    function scheduleRollOff(): void {
        if (rollOffQueued) return;
        rollOffQueued = true;
        const deadline = performance.now() + ROLL_OFF_DEADLINE_MS;
        const attempt = (): void => {
            if (rollOffDisposed) return;
            const left = deadline - performance.now();
            if (left > 0 && userIsInteracting()) return whenIdle(attempt, left);
            rollOffQueued = false;
            runRollOff();
        };
        whenIdle(attempt, ROLL_OFF_DEADLINE_MS);
    }

    // Backstop for paths that add many turns at once without a turn end or a
    // send (a restore, a large history load): a pass whenever the feed first
    // holds clearly more turns than it keeps. A memo, so it fires on the
    // transition, not on every flush. A pass made while the reader was up in
    // older rows may keep them all, so it runs again once they're back at the
    // bottom.
    const docSize = createMemo(() => feedSize(paneModel.document()));
    const size = createMemo(() => (liveFeedOn() ? docSize() : null));
    const feedOverBudget = createMemo(() => {
        const s = size();
        return s !== null && sizeOverLimits(s, liveFeedTurns);
    });
    // Holds what it keeps: no more paging older turns in (see sizeAtBudget).
    const feedFull = createMemo(() => {
        const s = size();
        return s !== null && sizeAtBudget(s, liveFeedTurns);
    });
    createEffect(
        on(feedOverBudget, (over) => {
            if (over) scheduleRollOff();
        })
    );
    createEffect(
        on(
            followingBottom,
            (atBottom) => {
                if (atBottom && untrack(feedOverBudget)) scheduleRollOff();
            },
            { defer: true }
        )
    );

    // Roll-off points besides the history load and turn end (below): the next
    // send, and the pane going out of view.
    createEffect(
        on(
            () => {
                const doc = paneModel.document();
                const last = doc[doc.length - 1];
                return last?.type === "user_message" ? last.id : null;
            },
            (id) => {
                if (id) scheduleRollOff();
            },
            { defer: true }
        )
    );
    createEffect(
        on(
            hidden,
            (hidden) => {
                if (!hidden) return;
                scheduleRollOff();
                // A hidden pane's held rows stay held: leaving a pane and
                // coming back must not collapse what was open
                // (REPORT_AGENT_PANE_HELD_TOOLS_COLLAPSE_ON_RETURN_RCA_2026_10_17.md).
                // Their results may still leave memory after a grace, as
                // SPEC_AGENT_PANE_TOOL_OUTPUT_RETENTION_2026_10_13.md §2.3
                // wants: the rows keep their place and read the text back on
                // show (ToolBlock's load-when-open, gated on dormancy).
                const t = setTimeout(() => {
                    if (rollOffDisposed || !untrack(opts.hidden)) return;
                    heldResultsUnloadable = true;
                    scheduleRollOff();
                }, HIDDEN_HELD_UNLOAD_MS);
                onCleanup(() => {
                    clearTimeout(t);
                    heldResultsUnloadable = false;
                });
            },
            { defer: true }
        )
    );

    // While the pane holds more text than its budget (the finished turns'
    // budget plus room for the turn in flight), a pass runs every
    // BUDGET_PASS_MS: a long turn has no turn end or send to trigger one, and
    // `feedOverBudget` fires only on its transition (§2.6).
    // Independent of the live feed: results unload with it off too (the app-server
    // controller, `agent:livefeed` disabled), and tool completions schedule no
    // pass of their own.
    // The turn in flight has its own bound: a long turn of completed tool results
    // is trimmed at IN_FLIGHT_TEXT_BUDGET, not only once the whole pane also
    // holds the finished turns' allowance.
    const overTextBudget = createMemo(() => {
        const s = docSize();
        return s.lastTurnBytes > IN_FLIGHT_TEXT_BUDGET || s.bytes > LIVE_FEED_MAX_FINISHED_BYTES + IN_FLIGHT_TEXT_BUDGET;
    });
    createEffect(
        on(overTextBudget, (over) => {
            if (!over) return;
            const t = setInterval(scheduleRollOff, BUDGET_PASS_MS);
            onCleanup(() => clearInterval(t));
        })
    );

    // Scrolling up pages older lines in while the pane's range is contiguous
    // and under its budget. Once turns have rolled off the front, the lines
    // just before the loaded range no longer join what's on screen; once the
    // feed holds its budget, more would only roll off again. History takes
    // over in both cases.
    const canPageOlder = (): boolean => !liveFeedOn() || (rolledOffTurns() === 0 && !feedFull());
    // Earlier turns are in History when they rolled off, or when the
    // transcript has lines before the loaded range that the feed won't page
    // in. A new session's divider no longer hides what came before it.
    const earlierHistoryAvailable = createMemo(
        () => liveFeedOn() && (rolledOffTurns() > 0 || (history.historyOffset() > 0 && feedFull()))
    );
    // "N earlier turns" only when N is the whole story: everything before the
    // feed was loaded from line 0 and rolled off here.
    const earlierTurnsKnown = (): number | undefined =>
        liveFeedOn() && rolledOffTurns() > 0 && history.historyOffset() === 0
            ? rolledOffTurns()
            : undefined;

    /** The pane's transcript was replaced by another: what rolled off the old one is not before this one. */
    const startOver = (): void => {
        batch(() => {
            setRolledOffTurns(0);
            setGapsBefore(new Set<string>());
        });
    };

    /** Reads an unloaded tool result back from its transcript line (§3.4). */
    const loadToolResult: ToolResultLoader = async (node) => {
        const result = await readToolResult(node, outputFormat(), outputLineReader(opts.blockId));
        if (!result) return false;
        paneModel.dispatchDoc({ type: "ResultLoaded", nodeId: node.id, result });
        return true;
    };

    return {
        liveFeedOn,
        liveFeedTurns,
        loadToolResult,
        canPageOlder,
        scheduleRollOff,
        gapsBefore,
        earlierHistoryAvailable,
        earlierTurnsKnown,
        setFollowingBottom,
        followingBottom,
        startOver,
    };
}
