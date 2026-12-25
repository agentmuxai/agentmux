// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Type definitions for the drone-run-state reducer (slice #10 in the
 * frontend reducer roadmap). Pairs with the master reducer-stack
 * status doc and closes the "drone-model.ts is not a reducer"
 * drift item from the Phase-1.5 lineage spec retired in #1928.
 *
 * Owns the per-drone-pane reactive cells that fold the
 * `dronerun:<id>` event stream (backend
 * `crates/srv/src/drone/executor/engine.rs::RunEvent`).
 * The view (`DroneViewModel`) keeps the canvas-edit cells
 * (draft graph, selection, palette interaction) — those are
 * pure UI editing state, not folded data.
 *
 * Cells owned here:
 *   - `runId` — active drone run id (`""` when no run is live).
 *   - `droneId` — id of the drone the active run was started for.
 *   - `status` — `"idle" | "running" | "done" | "failed"`.
 *   - `blockResults` — per-block last-run output keyed by block id;
 *     populated incrementally by `BlockDone` / `BlockError` events,
 *     and can be backfilled in bulk via `BackfilledFromRow` for the
 *     ultra-fast-drone race covered by PR #843.
 *   - `blockStatus` — per-block live status for the canvas nodes, folded from
 *     `block-started` / `waiting` / `needs_attention` / `block-done` events and
 *     backfilled from the persisted row on a terminal run; cleared by `Reset`.
 *   - `output` — final `RunDone.output` text (or stringified value).
 *   - `error` — final `RunFailed.error` text.
 *   - `closed` — terminal flag set by `Disposed`. After it flips,
 *     every subsequent command emits `post-close-command-dropped`.
 */

import type { DroneBlockState } from "@/app/store/rpc-api";

/** What we render in the Agent block inspector for the last run. Mirror
 *  of the wire `AgentRunResult` flattened into the snake_case drone
 *  block-output shape (`response`, `cost_usd`). Errors arrive via
 *  `BlockError` and reuse the same slot. */
export interface AgentBlockResult {
    response: string;
    costUsd?: number;
    error?: string;
}

export type DroneRunStatus = "idle" | "running" | "done" | "failed";

/**
 * One block's live state in the active (or last) run, drawn on its canvas node.
 * `pending`/`done`/`error`/`skipped`/`running` mirror the persisted
 * `DroneBlockState.status` the executor writes; `waiting` (a Wait block holding
 * for a time or an event), `waiting-on-person` (an Approval block stopped until
 * a person answers) and `needs-attention` (a block that was in flight when the
 * run stopped, awaiting a person's decision) exist only live, from the
 * `waiting` / `needs_attention` run events.
 */
export type BlockRunStatus =
    | "pending"
    | "running"
    | "waiting"
    | "waiting-for-slot"
    | "waiting-on-person"
    | "needs-attention"
    | "done"
    | "error"
    | "skipped";

export interface DroneRunState {
    closed: boolean;
    runId: string;
    droneId: string;
    status: DroneRunStatus;
    blockResults: Record<string, AgentBlockResult>;
    /** Per-block live status by block id; empty when no run has touched the canvas. */
    blockStatus: Record<string, BlockRunStatus>;
    /** The pass a loop block is on, by block id (the first pass has no event, so absent means 1). */
    loopIterations: Record<string, number>;
    output: string;
    error: string;
}

export const initialState = (): DroneRunState => ({
    closed: false,
    runId: "",
    droneId: "",
    status: "idle",
    blockResults: {},
    blockStatus: {},
    loopIterations: {},
    output: "",
    error: "",
});

/** Shape of one backfilled block row from `DroneRun.block_states`, used by
 *  `BackfilledFromRow` for the codex-P2 race recovery on PR #843.
 *
 *  Derived from `DroneBlockState` rather than restated: this was the third
 *  hand-written copy of that shape (Rust, the ambient global, and here), and
 *  the ambient one is now generated. `blockId` is the map key the reducer
 *  folds in alongside the row, which is why it is added rather than picked. */
type BackfilledBlock = { blockId: string } & Pick<
    DroneBlockState,
    "status" | "output" | "error"
>;

export type DroneRunCommand =
    /**
     * The `Run` button kicked off a fresh drone run. Resets folded
     * state so the inspector starts clean. Fires before subscription.
     */
    | { type: "RunStarted"; runId: string; droneId: string }
    /** Backend `BlockStarted` event: the block is running. */
    | { type: "BlockStarted"; blockId: string }
    /**
     * Backend `Waiting` event: the block stopped at a Wait or Approval block.
     * `waitingOnPerson` is true only for an approval: the run event carries a
     * label and no key for one (its key stays inside AgentMux), where a timed
     * wait carries `resume_at` and an event wait carries its key.
     */
    | { type: "BlockWaiting"; blockId: string; waitingOnPerson: boolean }
    /** Backend `WaitEnded` event: the wait is over; the block is finishing. */
    | { type: "BlockWaitEnded"; blockId: string }
    /** Backend `AgentSlot` event: the block waits for a free agent slot (`waiting`), or has just got one. */
    | { type: "BlockAgentSlot"; blockId: string; waiting: boolean }
    /**
     * Backend `NeedsAttention` event: this block was in flight when the run
     * stopped and may already have done its work; it waits for a person's
     * decision (`AttentionAnswered`).
     */
    | { type: "BlockNeedsAttention"; blockId: string; reason: string }
    /** Backend `AttentionAnswered`: `skip` takes the block as finished, anything else runs it again. */
    | { type: "AttentionAnswered"; blockId: string; choice: string }
    /** Backend `LoopIteration`: the loop guard sent the run round again; `iteration` is the pass starting. */
    | { type: "LoopIteration"; blockId: string; iteration: number }
    /**
     * Backend `BlockDone` event. Folds `output` into
     * `blockResults[blockId]` via `parseBlockOutput`.
     */
    | { type: "BlockDone"; blockId: string; output: unknown }
    /**
     * Backend `BlockError` event. Stores the error message in
     * `blockResults[blockId]` so the inspector surfaces it.
     */
    | { type: "BlockError"; blockId: string; error: string }
    /**
     * Backend `RunDone` event. Sets status=done, copies the final
     * output. Does NOT clear blockResults — the inspector still
     * wants to show per-block results after completion.
     */
    | { type: "RunDone"; output: unknown }
    /**
     * Backend `RunFailed` event. Sets status=failed, copies the
     * error.
     */
    | { type: "RunFailed"; error: string }
    /**
     * The server saves a step's state before it sends the event, and the client only listens once the run call has
     * answered, so the first steps' events are lost. Their state, read from the run's row just after subscribing, fills
     * in the steps nothing has been heard about; a live event always wins.
     */
    | { type: "SeededFromRow"; runId: string; blocks: { blockId: string; status: "running" | "waiting-for-slot" }[] }
    /**
     * Race recovery for ultra-fast drones: when the run finished
     * before this client subscribed, the events fired into the void
     * but the backend persisted final block states in the
     * `DroneRun` row. The view dispatches this command after
     * `refreshRuns` if the active run is already terminal so the
     * inspector still shows per-block output. Idempotent — empty
     * blocks array yields no event.
     */
    | {
          type: "BackfilledFromRow";
          runId: string;
          droneId: string;
          status: DroneRunStatus;
          output: string;
          error: string;
          blocks: BackfilledBlock[];
      }
    /**
     * View tear-down (`New drone`, open a different one). Returns
     * to the initial state but stays subscribable. Distinct from
     * `Disposed`, which is terminal.
     */
    | { type: "Reset" }
    /**
     * The pane is being torn down. After this command runs, every
     * subsequent command on this slot is a no-op. Idempotent.
     */
    | { type: "Disposed" };

export type DroneRunEvent =
    | { type: "run-started"; runId: string; droneId: string }
    | { type: "block-started"; blockId: string }
    | { type: "block-waiting"; blockId: string; waitingOnPerson: boolean }
    | { type: "block-wait-ended"; blockId: string }
    | { type: "block-agent-slot"; blockId: string; waiting: boolean }
    | { type: "block-needs-attention"; blockId: string; reason: string }
    | { type: "attention-answered"; blockId: string; choice: string }
    | { type: "loop-iteration"; blockId: string; iteration: number }
    | { type: "block-done"; blockId: string; result: AgentBlockResult }
    | { type: "block-error"; blockId: string; error: string }
    | { type: "run-done"; output: string }
    | { type: "run-failed"; error: string }
    | {
          type: "backfilled-from-row";
          runId: string;
          status: DroneRunStatus;
          blockCount: number;
      }
    | { type: "reset" }
    | { type: "disposed" }
    | { type: "post-close-command-dropped"; commandType: string };

export interface ReducerResult {
    state: DroneRunState;
    events: DroneRunEvent[];
}

/** Pull the response text + cost out of the `BlockDone.output` shape
 *  emitted by `drone/executor/blocks/agent.rs` (spec §4.3). The
 *  agent block returns `{ response, tokens, cost_usd }`; other blocks
 *  return arbitrary shapes that fall back to JSON-stringify. Pure
 *  function — safe inside the reducer + tests. */
export function parseBlockOutput(output: unknown): AgentBlockResult {
    if (output && typeof output === "object") {
        const o = output as Record<string, unknown>;
        if (typeof o["response"] === "string") {
            return {
                response: o["response"],
                costUsd:
                    typeof o["cost_usd"] === "number"
                        ? (o["cost_usd"] as number)
                        : undefined,
            };
        }
    }
    return {
        response: typeof output === "string" ? output : JSON.stringify(output ?? null),
    };
}
