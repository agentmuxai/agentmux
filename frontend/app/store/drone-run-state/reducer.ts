// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pure reducer for the drone-run-state slice (#10).
 *
 * Mirrors slice #9 (browser-pane-state) — same `update(state, command) →
 * { state, events }` shape, same idempotency rules, same no-throw policy,
 * same post-close-command-dropped gate. See `types.ts` for cell-level
 * documentation.
 *
 * Invariants:
 *   1. Once `closed` flips true, every subsequent command emits
 *      `post-close-command-dropped` and returns the unchanged state.
 *      `Disposed` itself is idempotent (second dispatch is a no-op).
 *   2. `RunStarted` resets every folded cell (blockResults, blockStatus,
 *      loopIterations, output, error) — the canvas restarts clean each run.
 *   3. `BlockDone` / `BlockError` write to `blockResults[blockId]`
 *      atomically, and every block event folds into `blockStatus`
 *      (started → running, waiting → waiting/waiting-on-person,
 *      needs-attention, done, error) for the canvas nodes.
 *   4. `RunDone` / `RunFailed` flip status to terminal but do NOT
 *      clear `blockResults` — the inspector still wants to render
 *      per-block output after completion.
 *   5. `BackfilledFromRow` only writes blocks that have a meaningful
 *      output/error (status === "done" or "error"); other states are
 *      skipped. It overwrites existing `blockResults` because backfill
 *      is the authoritative final state from persistence — any partial
 *      data accumulated mid-run is stale.
 *   6. `Reset` returns to `initialState()` (preserves `closed=false`).
 */

import { pickHandler } from "@/util/handler-map";
import {
    initialState,
    parseBlockOutput,
    BlockRunStatus,
    ReducerResult,
    DroneRunCommand,
    DroneRunState,
} from "./types";

type Cmd<T extends DroneRunCommand["type"]> = Extract<DroneRunCommand, { type: T }>;

type Handlers = {
    [T in DroneRunCommand["type"]]: (state: DroneRunState, command: Cmd<T>) => ReducerResult;
};

// Commands: one function each, picked by `update` through `HANDLERS`.

function onRunStarted(state: DroneRunState, command: Cmd<"RunStarted">): ReducerResult {
    return {
        state: {
            ...state,
            runId: command.runId,
            droneId: command.droneId,
            status: "running",
            blockResults: {},
            blockStatus: {},
            loopIterations: {},
            output: "",
            error: "",
        },
        events: [
            {
                type: "run-started",
                runId: command.runId,
                droneId: command.droneId,
            },
        ],
    };
}

/** The state with one block's live status folded in; a fresh map, so the store's identity check projects it. */
function withBlockStatus(state: DroneRunState, blockId: string, status: BlockRunStatus): DroneRunState {
    return { ...state, blockStatus: { ...state.blockStatus, [blockId]: status } };
}

function onBlockStarted(state: DroneRunState, command: Cmd<"BlockStarted">): ReducerResult {
    return {
        state: withBlockStatus(state, command.blockId, "running"),
        events: [{ type: "block-started", blockId: command.blockId }],
    };
}

function onBlockWaiting(state: DroneRunState, command: Cmd<"BlockWaiting">): ReducerResult {
    const status: BlockRunStatus = command.waitingOnPerson ? "waiting-on-person" : "waiting";
    return {
        state: withBlockStatus(state, command.blockId, status),
        events: [{ type: "block-waiting", blockId: command.blockId, waitingOnPerson: command.waitingOnPerson }],
    };
}

function onBlockAgentSlot(state: DroneRunState, command: Cmd<"BlockAgentSlot">): ReducerResult {
    return {
        state: withBlockStatus(state, command.blockId, command.waiting ? "waiting-for-slot" : "running"),
        events: [{ type: "block-agent-slot", blockId: command.blockId, waiting: command.waiting }],
    };
}

function onBlockWaitEnded(state: DroneRunState, command: Cmd<"BlockWaitEnded">): ReducerResult {
    return {
        state: withBlockStatus(state, command.blockId, "running"),
        events: [{ type: "block-wait-ended", blockId: command.blockId }],
    };
}

function onBlockNeedsAttention(state: DroneRunState, command: Cmd<"BlockNeedsAttention">): ReducerResult {
    return {
        state: withBlockStatus(state, command.blockId, "needs-attention"),
        events: [{ type: "block-needs-attention", blockId: command.blockId, reason: command.reason }],
    };
}

function onAttentionAnswered(state: DroneRunState, command: Cmd<"AttentionAnswered">): ReducerResult {
    return {
        state: withBlockStatus(state, command.blockId, command.choice === "skip" ? "done" : "running"),
        events: [{ type: "attention-answered", blockId: command.blockId, choice: command.choice }],
    };
}

function onLoopIteration(state: DroneRunState, command: Cmd<"LoopIteration">): ReducerResult {
    const running = withBlockStatus(state, command.blockId, "running");
    return {
        state: { ...running, loopIterations: { ...state.loopIterations, [command.blockId]: command.iteration } },
        events: [{ type: "loop-iteration", blockId: command.blockId, iteration: command.iteration }],
    };
}

function onBlockDone(state: DroneRunState, command: Cmd<"BlockDone">): ReducerResult {
    const result = parseBlockOutput(command.output);
    const started = withBlockStatus(state, command.blockId, "done");
    return {
        state: {
            ...started,
            blockResults: {
                ...state.blockResults,
                [command.blockId]: result,
            },
        },
        events: [
            { type: "block-done", blockId: command.blockId, result },
        ],
    };
}

function onBlockError(state: DroneRunState, command: Cmd<"BlockError">): ReducerResult {
    const started = withBlockStatus(state, command.blockId, "error");
    return {
        state: {
            ...started,
            blockResults: {
                ...state.blockResults,
                [command.blockId]: { response: "", error: command.error },
            },
        },
        events: [
            { type: "block-error", blockId: command.blockId, error: command.error },
        ],
    };
}

function onRunDone(state: DroneRunState, command: Cmd<"RunDone">): ReducerResult {
    const output =
        typeof command.output === "string"
            ? command.output
            : JSON.stringify(command.output ?? null);
    return {
        state: {
            ...state,
            status: "done",
            output,
        },
        events: [{ type: "run-done", output }],
    };
}

function onRunFailed(state: DroneRunState, command: Cmd<"RunFailed">): ReducerResult {
    return {
        state: {
            ...state,
            status: "failed",
            error: command.error,
        },
        events: [{ type: "run-failed", error: command.error }],
    };
}

function onBackfilledFromRow(state: DroneRunState, command: Cmd<"BackfilledFromRow">): ReducerResult {
    if (command.blocks.length === 0 && state.status === command.status) {
        return { state, events: [] };
    }
    const blockResults: Record<string, ReturnType<typeof parseBlockOutput>> = {};
    const blockStatus: Record<string, BlockRunStatus> = {};
    for (const b of command.blocks) {
        // Every persisted block's status reaches the canvas, not only the two that carry a result.
        blockStatus[b.blockId] = b.status;
        if (b.status === "done") {
            blockResults[b.blockId] = parseBlockOutput(b.output);
        } else if (b.status === "error") {
            blockResults[b.blockId] = {
                response: "",
                error: b.error ?? "block failed",
            };
        }
    }
    return {
        state: {
            ...state,
            runId: command.runId,
            droneId: command.droneId,
            status: command.status,
            blockResults,
            blockStatus,
            loopIterations: {},
            output: command.output,
            error: command.error,
        },
        events: [
            {
                type: "backfilled-from-row",
                runId: command.runId,
                status: command.status,
                blockCount: Object.keys(blockResults).length,
            },
        ],
    };
}

function onSeededFromRow(state: DroneRunState, command: Cmd<"SeededFromRow">): ReducerResult {
    if (state.runId !== command.runId || state.status !== "running") return { state, events: [] };
    const unheard = command.blocks.filter((b) => !state.blockStatus[b.blockId]);
    if (unheard.length === 0) return { state, events: [] };
    const blockStatus = { ...state.blockStatus };
    for (const b of unheard) blockStatus[b.blockId] = b.status;
    return { state: { ...state, blockStatus }, events: [] };
}

function onReset(state: DroneRunState): ReducerResult {
    return {
        state: { ...initialState(), closed: state.closed },
        events: [{ type: "reset" }],
    };
}

function onDisposed(state: DroneRunState): ReducerResult {
    if (state.closed) return { state, events: [] };
    return {
        state: { ...state, closed: true },
        events: [{ type: "disposed" }],
    };
}

const HANDLERS: Handlers = {
    RunStarted: onRunStarted,
    BlockStarted: onBlockStarted,
    BlockWaiting: onBlockWaiting,
    BlockWaitEnded: onBlockWaitEnded,
    BlockAgentSlot: onBlockAgentSlot,
    BlockNeedsAttention: onBlockNeedsAttention,
    AttentionAnswered: onAttentionAnswered,
    LoopIteration: onLoopIteration,
    BlockDone: onBlockDone,
    BlockError: onBlockError,
    RunDone: onRunDone,
    RunFailed: onRunFailed,
    SeededFromRow: onSeededFromRow,
    BackfilledFromRow: onBackfilledFromRow,
    Reset: onReset,
    Disposed: onDisposed,
};

export function update(
    state: DroneRunState,
    command: DroneRunCommand,
): ReducerResult {
    if (state.closed && command.type !== "Disposed") {
        return {
            state,
            events: [
                {
                    type: "post-close-command-dropped",
                    commandType: command.type,
                },
            ],
        };
    }

    const handle = pickHandler("drone-run", HANDLERS, command.type) as
        | ((state: DroneRunState, command: DroneRunCommand) => ReducerResult)
        | undefined;
    if (!handle) return { state, events: [] };
    return handle(state, command);
}
