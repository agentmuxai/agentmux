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
import { cancelStreamFlush, noteFlushDetail, requestStreamFlush, userIsInteracting, type FlushRate } from "./stream-scheduler";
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
     * Given `shouldYield` (the inbox's slice) it lands one slice and asks the
     * scheduler for the rest.
     */
    flushNow(shouldYield?: () => boolean): void;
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
 * A flush of start-up rows (a container coming up, a CLI install) for a pane with no turn waiting on
 * them. They are not the model working: a container agent's container is started before its first
 * message, and the pane must not read "Working…" (and queue what the user types) for that. With a turn
 * submitted or streaming they still count, so a long image pull is not taken for a hung turn.
 */
function idleNoticeOnly(model: AgentPaneModel, added: DocumentNode[], updated: DocumentNode[], other: number): boolean {
    const phase = model.state?.turnPhase?.kind;
    if (phase == null || phase === "Submitting" || phase === "Streaming" || phase === "Interrupting") return false;
    const nodes = [...added, ...updated];
    return other === 0 && nodes.length > 0 && nodes.every((n) => n.type === "cli_notice");
}

/** What a queue holds for one flush, in the order it lands. */
interface PendingWork {
    newNodes: DocumentNode[];
    updates: DocumentNode[];
    chunks: PendingChunk[];
    shellCreates: PendingShellCreate[];
    shellChunks: PendingShellChunk[];
    shellExits: PendingShellExit[];
}

/** New nodes (or updates) one slice takes from the scheduler: StreamFlush runs the reducer over each, and each row renders, after the store writes the slice clock sees. */
export const NODES_PER_SLICE = 60;
/** The same while the user is typing or pointing: a few rows a frame, so the render after the batch stays short. */
export const NODES_PER_SLICE_INTERACTING = 8;

/**
 * Lands one slice of `work` in the documented order: StreamFlush (new + updated nodes) → ToolChunkAppend → ShellNodeCreate →
 * ShellChunkAppend → ShellStatusUpdate → StreamFlushObserved, and returns what it did not land. With no `shouldYield` it
 * lands everything. With one it stops once the slice is used (a dispatch always completes, and each list lands at least
 * one item before it asks), and a later list never lands before an earlier one is whole, so the order is the one an
 * unsliced flush has: the updates go with the last of the new nodes, and chunks wait for the nodes they belong to.
 * Must run inside the pane's one batch().
 */
function landSlice(model: AgentPaneModel, work: PendingWork, shouldYield?: () => boolean): PendingWork {
    const left: PendingWork = { newNodes: [], updates: [], chunks: [], shellCreates: [], shellChunks: [], shellExits: [] };
    // Document mutation first — the reducer owns dedup, in-place updates, and the markdown-content merge. StreamFlush
    // must run BEFORE ToolChunkAppend so that any ToolNode created by this flush exists before we try to append chunks to
    // it (the MPS late-subscribe case drops chunks that arrive first).
    const cap = shouldYield ? (userIsInteracting() ? NODES_PER_SLICE_INTERACTING : NODES_PER_SLICE) : Number.POSITIVE_INFINITY;
    const newNow = work.newNodes.slice(0, cap);
    left.newNodes = work.newNodes.slice(newNow.length);
    // An update goes with the first slice in which its node is in the document (one already there, or one of this slice's new
    // nodes), so a session boundary in a slice retires a tool an update of the same backlog names, as one flush does. The
    // updates of a node still to come, and every update after one that waited for the same node, wait for it; a slice takes
    // at most `cap` updates.
    const later = new Set(left.newNodes.map((n) => n.id));
    const updatesNow: DocumentNode[] = [];
    for (const u of work.updates) {
        if (updatesNow.length < cap && !later.has(u.id)) updatesNow.push(u);
        else {
            left.updates.push(u);
            later.add(u.id); // a later update of the same node must not overtake this one
        }
    }
    model.dispatchDoc({ type: "StreamFlush", newNodes: newNow, updatedNodes: updatesNow });
    let blocked = left.newNodes.length > 0 || left.updates.length > 0 || (shouldYield?.() ?? false);
    // Each later list lands from its head, in order, until the slice is used; a list after a blocked one is kept whole.
    const land = <T,>(list: T[], dispatch: (item: T) => void): T[] => {
        if (blocked) return list;
        let i = 0;
        while (i < list.length) {
            dispatch(list[i++]);
            if (shouldYield?.()) break;
        }
        const rest = list.slice(i);
        blocked = rest.length > 0 || (list.length > 0 && (shouldYield?.() ?? false));
        return rest;
    };
    left.chunks = land(work.chunks, ({ toolId, chunk }) => model.dispatchDoc({ type: "ToolChunkAppend", toolId, chunk }));
    left.shellCreates = land(work.shellCreates, ({ node }) => model.dispatchDoc({ type: "ShellNodeCreate", node }));
    left.shellChunks = land(work.shellChunks, ({ shellId, chunk }) => model.dispatchDoc({ type: "ShellChunkAppend", shellId, chunk }));
    left.shellExits = land(work.shellExits, ({ shellId, status, exitCode, exitedAt }) =>
        model.dispatchDoc({ type: "ShellStatusUpdate", shellId, status, exitCode, exitedAt }));
    const chunksDone = work.chunks.length - left.chunks.length;
    const createsDone = work.shellCreates.length - left.shellCreates.length;
    // Lifecycle counter bump — agent-pane-state owns streaming metadata (active flag + bufferSize + lastEventTime).
    model.dispatchPane({
        type: "StreamFlushObserved",
        addedCount: newNow.length,
        at: Date.now(),
        // Shell CHUNKS and EXITS are excluded deliberately: they are a background process writing to (or closing) its own
        // dock row, which says nothing about whether the model is working. Every other queue does imply turn activity — a
        // new node, an update, a tool chunk, or the agent opening a shell in the first place. Without this split, output
        // from a long-lived background shell refreshed the turn idle clock on every flush and pinned the pane in Streaming
        // for as long as that process lived.
        turnRelevant:
            (newNow.length > 0 || updatesNow.length > 0 || chunksDone > 0 || createsDone > 0)
            && !idleNoticeOnly(model, newNow, updatesNow, chunksDone + createsDone),
    });
    return left;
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

    /**
     * Lands what is pending. From the scheduler it is given `shouldYield` and lands one slice (see `landSlice`), keeps the
     * rest, in order and in front of anything pushed since, and returns true so the scheduler asks again in a later
     * frame; `flushNow` gives it none and lands everything.
     */
    function flushPendingNodes(shouldYield?: () => boolean): boolean {
        if (pendingNew.length === 0 && pendingUpdates.length === 0 && pendingChunks.length === 0
            && pendingShellCreates.length === 0 && pendingShellChunks.length === 0 && pendingShellExits.length === 0) return false;

        const work: PendingWork = {
            newNodes: pendingNew,
            updates: pendingUpdates,
            chunks: pendingChunks,
            shellCreates: pendingShellCreates,
            shellChunks: pendingShellChunks,
            shellExits: pendingShellExits,
        };
        pendingNew = [];
        pendingUpdates = [];
        pendingChunks = [];
        pendingShellCreates = [];
        pendingShellChunks = [];
        pendingShellExits = [];
        noteFlushDetail(`nodes=${work.newNodes.length} updates=${work.updates.length} chunks=${work.chunks.length} shell=${work.shellCreates.length + work.shellChunks.length + work.shellExits.length}`);

        // Wrap every store write in a single Solid batch so all reactive effects (partition memo → <Index> reconciler,
        // DocumentRow re-renders, pane-state observers) settle together in one synchronous pass: interleaved re-renders
        // were the confirmed replaceChild / reconcileArrays crash (render_trail 2026-06-05). This batch() call is the ONLY
        // one for the whole hook.
        let left: PendingWork = work;
        batch(() => {
            left = landSlice(model, work, shouldYield);
        });
        pendingNew = left.newNodes.concat(pendingNew);
        pendingUpdates = left.updates.concat(pendingUpdates);
        pendingChunks = left.chunks.concat(pendingChunks);
        pendingShellCreates = left.shellCreates.concat(pendingShellCreates);
        pendingShellChunks = left.shellChunks.concat(pendingShellChunks);
        pendingShellExits = left.shellExits.concat(pendingShellExits);
        return left.newNodes.length + left.updates.length + left.chunks.length + left.shellCreates.length
            + left.shellChunks.length + left.shellExits.length > 0;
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
        flushNow(shouldYield) {
            // Withdraw the pending request too (not just rely on its
            // empty-queue no-op), so the scheduler doesn't hold a slot for it.
            cancelStreamFlush(schedulerId);
            if (flushPendingNodes(shouldYield)) requestStreamFlush(schedulerId, flushPendingNodes, rate, true);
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
