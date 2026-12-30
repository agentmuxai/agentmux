// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * createStreamFlushQueue — the single shared RAF-batching mechanism behind
 * useAgentStream's document writes.
 *
 * `tool_chunk` MPS events previously called dispatchDoc(ToolChunkAppend)
 * directly — one immediate signal write per chunk. During active tool
 * streaming that means many independent signal writes, each triggering its
 * own Solid reactive flush. When a chunk write races with a concurrent RAF
 * StreamFlush (both live in the same browser task), two separate
 * runUpdates frames can interleave, leaving the <Index> reconciler holding
 * a stale `current` array → replaceChild NotFoundError. The fix: every
 * producer — the core NDJSON parse loop, tool-chunk streaming, persistent-
 * shell streaming, and turn-lifecycle's "Interrupted by user" row — queues
 * its pending state HERE and only here, so all documentAtom writes from
 * streaming originate from one code path and settle in one reactive frame.
 * (Retro: RETRO_REPLACECHILD_CRASH_2026-06-06.md; see also
 * SPEC_REPLACECHILD_CRASH_FULL_ANALYSIS_AND_FIX_2026-06-06.md §3.1.)
 *
 * THIS MODULE OWNS THE ONLY FLUSH-SCHEDULING CALL SITE AND THE ONLY
 * `batch()` CALL SITE for the whole useAgentStream hook. Do not add a
 * second one anywhere else — give every new producer a `pushXxx` method
 * here instead of scheduling its own flush. See useAgentStream.ts's module
 * doc for the full crash history this guards against.
 */

import { batch } from "solid-js";
import type { AgentPaneModel } from "@/app/store/agent-pane-model";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { bashDescription, isAcceptedBackgroundLaunch, parseTaskNotification } from "../../agent-model/tool-adapter";
import { injectedTurn } from "../../agent-model/cli-wrappers";
import { isRemotePane } from "@/app/store/remote-pane-guard";
import { cancelStreamFlush, requestStreamFlush, type FlushRate } from "./stream-scheduler";
import type { DocumentNode, ShellNode, ToolLogChunk } from "../../agent-model/types";

// Unique per queue instance, not per block: a pane that remounts briefly has
// two queues for the same block, and the old one's unmount-time cancel must
// not withdraw the new one's request.
let queueSeq = 0;

/**
 * Fire-and-forget push of a `ToolNode`'s current status to srv, for
 * `muxspect dock`'s diagnostic snapshot. Deliberately NOT routed through
 * this module's batch()/RAF machinery — it's a plain network call with no
 * DOM/reactive-store effect, so it doesn't interact with the crash history
 * that machinery guards against (see module doc comment). Silently ignores
 * non-tool nodes and RPC failures (best-effort telemetry, never blocks or
 * surfaces an error for the actual document write).
 * See docs/specs/SPEC_MUXSPECT_DOCK_DIAGNOSIS_AND_REMEDIATION_2026_08_06.md §3.1.
 *
 * Also sends `run_in_background` (issue #2518): `status` alone can't tell a
 * human reading `muxspect dock` apart an accepted background launch (whose
 * raw ToolNode status goes terminal within ~a second) from an ordinary
 * finished call — the actual dock row's `running` classification for that
 * case happens entirely client-side, in `tool-adapter.ts`, which the server
 * never sees. This flag is the one bit that survives the trip.
 *
 * Uses `isAcceptedBackgroundLaunch`, NOT the raw `params.run_in_background`
 * flag (codex P2 / reagent P1 on PR #2520): the raw flag is true on every
 * call that merely REQUESTED backgrounding, most of which the harness
 * resolves synchronously (issue #2518's own motivating session: 11 of 17).
 * Tagging all of those `bg` would make the column noisy on the common
 * case instead of a signal.
 */
function pushDockNodeStatus(model: AgentPaneModel, node: DocumentNode) {
    // A remote pane writes nothing for the agent it shows (remote-pane-guard.ts, which also refuses these calls).
    if (isRemotePane(model.blockId)) return;
    if (node.type === "tool") {
        void RpcApi.DockNodeStatusCommand(TabRpcClient, {
            blockid: model.blockId,
            node_id: node.id,
            tool_name: node.toolName ?? node.tool,
            status: node.status,
            timestamp: node.timestamp,
            run_in_background: isAcceptedBackgroundLaunch(node) || undefined,
        }).catch(() => {});
        // Narrate the handoff. This is the moment the pane goes quiet about a
        // command that is still running, and today says nothing about it.
        //
        // Keyed on isAcceptedBackgroundLaunch, not the raw run_in_background
        // flag, for the same reason the dock column is: the raw flag is true on
        // every call that merely REQUESTED backgrounding, most of which the
        // harness resolves synchronously (#2518: 11 of 17 in its own session).
        // Narrating those would be both wrong and a wasted model call each.
        //
        // dedupe_key is the node id — a node can be re-observed, and the
        // backend drops a repeat before spawning anything.
        // A call with a description is narrated by useBackgroundHandoffNarration in the model's words.
        if (isAcceptedBackgroundLaunch(node) && !bashDescription(node)) {
            const command = (node.params as { command?: unknown } | undefined)?.command;
            if (typeof command === "string" && command.trim() !== "") {
                void RpcApi.AmbientNarrateCommand(TabRpcClient, {
                    blockid: model.blockId,
                    kind: "background_task",
                    context: command,
                    dedupe_key: node.id,
                }).catch(() => {});
            }
        }
        return;
    }
    // A declared-background task's real terminal outcome arrives as a
    // `user_message` carrying a `<task-notification>` — not a change to any
    // ToolNode's own status (that stays "success" forever, the raw
    // tool_result's own outcome, once accepted). Mirror it into the durable
    // Background Task Registry via a dedicated command rather than
    // DockNodeStatusCommand above (see CommandBackgroundTaskCompletionData's
    // doc comment for why reusing that one would be unsafe). `node_id` here
    // is deliberately the notification's own toolUseId — the ORIGINATING
    // call's id, not this user_message node's id — since that's the row
    // `docknodestatus` created and the join key back to it.
    const injected = injectedTurn(node);
    if (injected) {
        const completion = parseTaskNotification(injected.text);
        if (completion) {
            void RpcApi.BackgroundTaskCompletionCommand(TabRpcClient, {
                blockid: model.blockId,
                node_id: completion.toolUseId,
                status: completion.status,
                timestamp: injected.timestamp,
            }).catch(() => {});
        }
    }
}

type PendingChunk = { toolId: string; chunk: ToolLogChunk };
type PendingShellCreate = { node: ShellNode };
type PendingShellChunk = { shellId: string; chunk: ToolLogChunk };
type PendingShellExit = { shellId: string; status: ShellNode["status"]; exitCode: number; exitedAt: number };

/**
 * Who may still hold the rows a call's output belongs to: the transcript cursor, of a hidden pane or behind a read.
 * The reducer drops a line whose row is not there, so the flush places what it can first and keeps the rest of the
 * output until nothing is waiting.
 */
export interface RowHolder {
    release(): void;
    busy(): boolean;
    whenIdle(cb: () => void): void;
}

export interface StreamFlushQueue {
    /**
     * Queue a brand-new document node for the next flush. Does NOT itself
     * schedule a flush — callers decide when (mirrors the legacy
     * per-NDJSON-line batching, which schedules once per parsed chunk of
     * lines rather than once per node).
     */
    pushNewNode(node: DocumentNode): void;
    /** Queue an in-place update to an existing document node. Same non-scheduling contract as `pushNewNode`. */
    pushUpdatedNode(node: DocumentNode): void;
    /** True if there is at least one queued new or updated node (used to decide whether to call `scheduleFlush()`). */
    hasPendingNewOrUpdated(): boolean;
    /** The new nodes queued since the last flush, which the document doesn't hold yet. */
    pendingNewNodes(): readonly DocumentNode[];
    pushToolChunk(toolId: string, chunk: ToolLogChunk): void;
    pushShellCreate(node: ShellNode): void;
    pushShellChunk(shellId: string, chunk: ToolLogChunk): void;
    pushShellExit(shellId: string, status: ShellNode["status"], exitCode: number, exitedAt: number): void;
    /** Request a flush from the app-wide stream scheduler if one isn't already pending. THE single flush-scheduling call site for this hook. */
    scheduleFlush(): void;
    /**
     * Flush everything pending synchronously, right now, instead of waiting
     * for the armed RAF. Exists for exactly one caller: the `session_end`
     * path must land the turn's own trailing document nodes BEFORE
     * dispatching `TurnEnd` — otherwise the tail flush arrives a frame
     * after the phase settles to Done.completed, and the reducer's
     * StreamFlushObserved re-promotion (deliberately kept by #2420 for
     * genuine multi-round continuations) reads the turn's own tail as "the
     * agent picked up another round," leaving the pane stuck on "Working…"
     * after the turn genuinely ended (log-confirmed: TurnEnd at t, Done →
     * Streaming via StreamFlushObserved at t+6ms, then nothing). Safe to
     * call with an RAF still armed: the eventual RAF callback finds empty
     * queues and no-ops, so no empty StreamFlushObserved is ever dispatched.
     * One thing can stay behind: tool output, while the row holder (`holdLinesFor`)
     * is busy. It is written once the holder is idle.
     */
    flushNow(): void;
    /** `rows` holds records still to be placed. A call's output and a shell are written after them (`RowHolder`). */
    holdLinesFor?(rows: RowHolder): void;
    /** Cancel any in-flight RAF and clear every pending queue (nodes, chunks, shell state). Used by the truncate-reset path. */
    resetAll(): void;
    /**
     * Narrower reset used on (re)mount — clears only the new/updated node
     * queues, matching the legacy onMount behavior which never touched the
     * chunk/shell queues or cancelled an in-flight RAF at that point.
     */
    resetNodeQueues(): void;
    /** Cancel a scheduled RAF without touching any pending arrays (used on unmount). */
    cancelScheduledFlush(): void;
}

/**
 * A row AgentMux writes of its own accord, which no turn answers: a start-up notice, an inline error, the line for how a
 * session was resumed, the card for memory it delivered, and the sender's copy of a message this agent sent (srv's
 * `jekt_echo.rs`; a held message's copy is written when it is delivered, turn or no turn). The compaction summary and a
 * command's output are context cards too, but the CLI writes them, so they count as before.
 */
function writtenByAgentMux(node: DocumentNode): boolean {
    if (node.type === "jekt_message") return node.direction === "outgoing";
    if (node.type === "context_delivery") return node.reason !== "command" && !node.items.some((i) => i.kind === "compaction_summary");
    return node.type === "cli_notice" || node.type === "agent_error" || node.type === "session_outcome";
}

/**
 * A flush of nothing but AgentMux's own rows for a pane with no turn waiting on them. None is proof that the model is
 * working, so they must not promote an idle or settled pane back to `Streaming` ("Working…"): no turn would end it, and a
 * typed message would wait for it. With a turn submitted or streaming they still count, so a long image pull is not taken
 * for a hung turn.
 */
function idleNoticeOnly(model: AgentPaneModel, added: DocumentNode[], updated: DocumentNode[], other: number): boolean {
    const phase = model.state?.turnPhase?.kind;
    if (phase == null || phase === "Submitting" || phase === "Streaming" || phase === "Interrupting") return false;
    const nodes = [...added, ...updated];
    return other === 0 && nodes.length > 0 && nodes.every(writtenByAgentMux);
}

/**
 * Whether a command's output counts as the turn going on. It does for a turn that is under way, and never starts one: the
 * last lines of a command whose turn was stopped come after the stop, and what a background command prints comes at any
 * time. A turn that is under way is known without it, by the call's own row and by what srv reports.
 */
function outputCounts(model: AgentPaneModel): boolean {
    const phase = model.state?.turnPhase?.kind;
    return phase == null || phase === "Streaming" || phase === "Interrupting";
}

/**
 * Whether a flush implies turn activity: a new node, an update, or the agent opening a shell in the first place does; a
 * command's output only in a turn that is under way.
 *
 * Shell CHUNKS and EXITS are left out deliberately, and the caller doesn't pass them: they are a background process writing
 * to (or closing) its own dock row, which says nothing about whether the model is working. Without this split, output from a
 * long-lived background shell refreshed the turn idle clock on every flush and pinned the pane in Streaming for as long as
 * that process lived. The module comment above already noted that an all-empty flush never dispatches; the gap was that a
 * shell-output-only flush is empty AS FAR AS THE TURN IS CONCERNED and still did.
 */
function isTurnRelevant(model: AgentPaneModel, added: DocumentNode[], updated: DocumentNode[], chunks: number, shellsOpened: number): boolean {
    const others = (outputCounts(model) ? chunks : 0) + shellsOpened;
    return (added.length > 0 || updated.length > 0 || others > 0) && !idleNoticeOnly(model, added, updated, others);
}

/** Each command's lines, in the order they came: the first, and `more` when there are others. */
function byCommand(lines: Array<readonly [string, ToolLogChunk]>): Map<string, { chunk: ToolLogChunk; more?: ToolLogChunk[] }> {
    const commands = new Map<string, { chunk: ToolLogChunk; more?: ToolLogChunk[] }>();
    for (const [id, chunk] of lines) {
        const command = commands.get(id);
        if (command) (command.more ??= []).push(chunk);
        else commands.set(id, { chunk });
    }
    return commands;
}

/** One flush's writes, in the documented order. */
function writeBatch(
    model: AgentPaneModel,
    {
        batchNew,
        batchUpdates,
        batchChunks,
        batchShellCreates,
        batchShellChunks,
        batchShellExits,
    }: {
        batchNew: DocumentNode[];
        batchUpdates: DocumentNode[];
        batchChunks: PendingChunk[];
        batchShellCreates: PendingShellCreate[];
        batchShellChunks: PendingShellChunk[];
        batchShellExits: PendingShellExit[];
    },
) {
    // Wrap every store write in a single Solid batch so all reactive
    // effects (partition memo → <Index> reconciler, DocumentRow
    // re-renders, pane-state observers) settle together in one
    // synchronous pass. Without batch(), the sequential writes below
    // can interleave reactive re-renders: the first write triggers
    // the <Index> outer reconciler, which starts inserting new DOM
    // rows; a later write (or a concurrent DocumentRow update
    // triggered by an earlier one) then mutates the same DOM subtree
    // mid-reconcile, causing reconcileArrays to call replaceChild on
    // a node that was just moved — the confirmed crash root cause
    // (render_trail 2026-06-05: replaceChild / reconcileArrays /
    // insertExpression in solid-js/web). See this module's top doc
    // comment: this batch() call is the ONLY one for the whole hook.
    batch(() => {
        // Document mutation first — the reducer owns dedup, in-place
        // updates, and the markdown-content merge. StreamFlush must run
        // BEFORE ToolChunkAppend so that any ToolNode created by this
        // flush exists before we try to append chunks to it. Chunks that
        // arrive before their ToolNode is created (the MPS late-subscribe
        // case) are dropped by the reducer's findToolIndex guard; ordering
        // StreamFlush first is the narrowest window possible.
        model.dispatchDoc({
            type: "StreamFlush",
            newNodes: batchNew,
            updatedNodes: batchUpdates,
        });
        // Tool-chunk appends after StreamFlush has committed the ToolNode.
        // One append for each command, with all its lines: each append copies the row list.
        for (const [toolId, lines] of byCommand(batchChunks.map((c) => [c.toolId, c.chunk]))) {
            model.dispatchDoc({ type: "ToolChunkAppend", toolId, ...lines });
        }
        // Shell: create nodes first, then chunks, then exits —
        // same ordering guarantee as the tool_chunk/StreamFlush pair.
        for (const { node } of batchShellCreates) {
            model.dispatchDoc({ type: "ShellNodeCreate", node });
        }
        for (const [shellId, lines] of byCommand(batchShellChunks.map((c) => [c.shellId, c.chunk]))) {
            model.dispatchDoc({ type: "ShellChunkAppend", shellId, ...lines });
        }
        for (const { shellId, status, exitCode, exitedAt } of batchShellExits) {
            model.dispatchDoc({ type: "ShellStatusUpdate", shellId, status, exitCode, exitedAt });
        }
        // Lifecycle counter bump — agent-pane-state owns streaming
        // metadata (active flag + bufferSize + lastEventTime).
        model.dispatchPane({
            type: "StreamFlushObserved",
            addedCount: batchNew.length,
            at: Date.now(),
            turnRelevant: isTurnRelevant(model, batchNew, batchUpdates, batchChunks.length, batchShellCreates.length),
        });
    });
}

/**
 * Build one flush queue for a mounted `useAgentStream` instance. `model` is
 * the per-pane dispatch handle — all six pending buffers below are wrapped
 * into ONE `batch()` and dispatched through it, in the documented order:
 * StreamFlush → ToolChunkAppend → ShellNodeCreate → ShellChunkAppend →
 * ShellStatusUpdate → StreamFlushObserved.
 */
export function createStreamFlushQueue(model: AgentPaneModel, rate?: () => FlushRate): StreamFlushQueue {
    let pendingNew: DocumentNode[] = [];
    let pendingUpdates: DocumentNode[] = [];
    let pendingChunks: PendingChunk[] = [];
    let pendingShellCreates: PendingShellCreate[] = [];
    let pendingShellChunks: PendingShellChunk[] = [];
    let pendingShellExits: PendingShellExit[] = [];
    const schedulerId = `${model.blockId}#${++queueSeq}`;
    let rows: RowHolder | undefined;
    let placing = false;
    /** Output kept back by the last flush, for rows not yet placed. */
    let waiting = false;

    function flushPendingNodes() {
        if (!placing && rows && pendingChunks.length + pendingShellCreates.length + pendingShellChunks.length + pendingShellExits.length > 0) {
            placing = true;
            try {
                rows.release();
            } finally {
                placing = false;
            }
        }
        // A flush made while placing (a turn's end) leaves the output: its row may be among those still to come.
        waiting = pendingChunks.length > 0 && (placing || !!rows?.busy());
        const batchChunks = waiting ? [] : pendingChunks;
        if (pendingNew.length === 0 && pendingUpdates.length === 0 && batchChunks.length === 0
            && pendingShellCreates.length === 0 && pendingShellChunks.length === 0 && pendingShellExits.length === 0) return;

        const batchNew = pendingNew;
        const batchUpdates = pendingUpdates;
        const batchShellCreates = pendingShellCreates;
        const batchShellChunks = pendingShellChunks;
        const batchShellExits = pendingShellExits;
        pendingNew = [];
        pendingUpdates = [];
        if (!waiting) pendingChunks = [];
        pendingShellCreates = [];
        pendingShellChunks = [];
        pendingShellExits = [];

        writeBatch(model, { batchNew, batchUpdates, batchChunks, batchShellCreates, batchShellChunks, batchShellExits });
    }

    // THE single flush-scheduling call site for the whole useAgentStream hook
    // — see module doc comment above. The frame it runs in is chosen by the
    // app-wide stream scheduler (stream-scheduler.ts): the next frame when the
    // user isn't interacting, or one pane per frame (oldest first, with a
    // starvation guard) while they are. Idempotent while a request is pending.
    function scheduleFlush() {
        requestStreamFlush(schedulerId, flushPendingNodes, rate);
    }

    return {
        pushNewNode(node) { pendingNew.push(node); pushDockNodeStatus(model, node); },
        pushUpdatedNode(node) { pendingUpdates.push(node); pushDockNodeStatus(model, node); },
        hasPendingNewOrUpdated() { return pendingNew.length > 0 || pendingUpdates.length > 0; },
        pendingNewNodes() { return pendingNew; },
        pushToolChunk(toolId, chunk) { pendingChunks.push({ toolId, chunk }); },
        pushShellCreate(node) { pendingShellCreates.push({ node }); },
        pushShellChunk(shellId, chunk) { pendingShellChunks.push({ shellId, chunk }); },
        pushShellExit(shellId, status, exitCode, exitedAt) { pendingShellExits.push({ shellId, status, exitCode, exitedAt }); },
        scheduleFlush,
        holdLinesFor(holder) {
            rows = holder;
            holder.whenIdle(() => {
                if (waiting) scheduleFlush();
            });
        },
        flushNow() {
            // Withdraw the pending request too (not just rely on its
            // empty-queue no-op), so the scheduler doesn't hold a slot for it.
            cancelStreamFlush(schedulerId);
            flushPendingNodes();
        },
        resetAll() {
            cancelStreamFlush(schedulerId);
            pendingNew = [];
            pendingUpdates = [];
            pendingChunks = [];
            pendingShellCreates = [];
            pendingShellChunks = [];
            pendingShellExits = [];
        },
        resetNodeQueues() {
            pendingNew = [];
            pendingUpdates = [];
        },
        cancelScheduledFlush() {
            cancelStreamFlush(schedulerId);
        },
    };
}
