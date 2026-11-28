// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane's inbox for the transcript messages srv sends it.
 *
 * Each message used to be decoded, ordered and parsed in the callback of the message itself, so a
 * burst (several agents streaming, or a broadcast answered at once) ran as many separate tasks, none
 * of them held to the app-wide stream scheduler's per-frame caps (stream-scheduler.ts). The inbox
 * keeps the messages in arrival order and hands them on in one go, in one Solid batch, when the
 * scheduler runs the pane's turn in a frame. A pane the user is on is due the next frame; a pane
 * that is shown but not focused waits about 30 Hz; a pane on a hidden tab takes the slow one-a-frame
 * slot. Nothing is dropped and the order never changes: a pane that waits simply hands on more
 * messages the next time.
 *
 * The inbox decides when, not what: the messages go on to the transcript cursor (transcript-cursor.ts),
 * which still orders, dedupes and reads gaps.
 */

import { batch } from "solid-js";
import { createHidingStreamFlushQueue } from "./hiding-stream-flush-queue";
import type { StreamFlushQueue } from "./stream-flush-queue";
import { paneFlushRate } from "./stream-flush-rate";
import { cancelStreamFlush, noteFlushDetail, requestStreamFlush, type FlushRate } from "./stream-scheduler";

export interface StreamInbox<T> {
    /** Keep `message` for the pane's next turn in a frame. */
    push(message: T): void;
    /** Hand on everything kept so far, now, in order. */
    flushNow(): void;
    /** Run `run` once the messages kept so far have been handed on: at once when none are kept, else in their turn, in order. */
    after(run: () => void): void;
    /** Messages kept and not yet handed on. */
    size(): number;
    /** The pane is going away: what is kept is dropped and no turn stays requested. */
    dispose(): void;
}

/**
 * A tool's or shell's output chunks reach the pane by their own subscription and are dropped by the reducer when
 * the node they belong to is not in the document yet. That node comes from a transcript record, which the inbox may still
 * be keeping. So a chunk (or a shell's create or exit) is queued in the inbox behind what it holds (`after`): a record that
 * arrived before the chunk is parsed before it, as it was when each message was parsed on arrival, and the chunk waits for
 * its turn in a slice instead of forcing the whole backlog on in the chunk's own task.
 */
export function withInboxFirst(queue: StreamFlushQueue, after: (run: () => void) => void): StreamFlushQueue {
    return {
        ...queue,
        pushToolChunk(toolId, chunk) {
            after(() => queue.pushToolChunk(toolId, chunk));
        },
        pushShellCreate(node) {
            after(() => queue.pushShellCreate(node));
        },
        pushShellChunk(shellId, chunk) {
            after(() => queue.pushShellChunk(shellId, chunk));
        },
        pushShellExit(shellId, status, exitCode, exitedAt) {
            after(() => queue.pushShellExit(shellId, status, exitCode, exitedAt));
        },
    };
}

/** What `createPaneInbox` hands the hook: the pane's flush queue (chunks queue behind the inbox) and the subscription. */
export interface PaneInbox<T> {
    queue: StreamFlushQueue;
    /** Subscribe to the block's file subject, keeping each message in the inbox for `deliver`. Returns the teardown. */
    subscribe(subject: { subscribe(fn: (msg: T) => void): { unsubscribe(): void } }, deliver: (msg: T) => void): () => void;
}

/**
 * One pane's inbox, made with its queue: `hide` gates every push as before (the memory reinjection's hidden turn),
 * the inbox drains at the pane's own rate (`paneFlushRate`) and writes what it parsed through `rawQueue` in the same turn.
 */
export function createPaneInbox<T>(blockId: string, rawQueue: StreamFlushQueue, hide: () => boolean): PaneInbox<T> {
    let inbox: StreamInbox<T> | undefined;
    const queue = createHidingStreamFlushQueue(withInboxFirst(rawQueue, (run) => (inbox ? inbox.after(run) : run())), hide);
    return {
        queue,
        subscribe(subject, deliver) {
            inbox = createStreamInbox<T>(
                blockId,
                deliver,
                () => paneFlushRate(blockId),
                (shouldYield) => rawQueue.flushNow(shouldYield),
            );
            const mine = inbox;
            const subscription = subject.subscribe((msg) => mine.push(msg));
            return () => {
                subscription.unsubscribe();
                mine.dispose();
                if (inbox === mine) inbox = undefined;
            };
        },
    };
}

let inboxSeq = 0;

/** What the inbox keeps in arrival order: a message for `deliver`, or work that must run after the messages before it. */
type Kept<T> = { message: T } | { run: () => void };

/**
 * `deliver` gets each message in arrival order. `blockId` names the pane to the scheduler as
 * `<blockId>#inbox-<n>`, so work waiting here counts as the block's work waiting
 * (`hasPendingStreamFlushForBlock`). `rate` is read afresh each frame. `afterHandOn` runs once
 * after each hand-on (the pane's flush queue lands what the messages parsed into); given `shouldYield` it lands only a
 * slice and asks for the rest itself.
 */
export function createStreamInbox<T>(
    blockId: string,
    deliver: (message: T) => void,
    rate?: () => FlushRate,
    afterHandOn?: (shouldYield?: () => boolean) => void,
): StreamInbox<T> {
    let kept: Kept<T>[] = [];
    let disposed = false;
    /** A hand-on is delivering: what it delivers is in order already, so work it makes runs at once. */
    let delivering = false;
    const schedulerId = `${blockId}#inbox-${++inboxSeq}`;

    /**
     * Hands on the kept messages in order. Run by the scheduler it is given `shouldYield` and stops when the slice is
     * used: what it parsed lands (`afterHandOn`), the rest goes back to the head of what is kept, in order, and it returns
     * true so the scheduler asks again in a later frame. Run by `flushNow` it has none and hands on everything.
     * The messages being handed on are taken out of `kept` first: delivering one can reach this inbox again (a tool chunk
     * asks to run after the messages, `withInboxFirst`), and that nested call must find nothing of this batch to
     * deliver a second time. The tail goes back before anything else can throw.
     */
    function handOn(shouldYield?: () => boolean): boolean {
        if (kept.length === 0) return false;
        const batchOfMessages = kept;
        kept = [];
        let handed = 0;
        batch(() => {
            delivering = true;
            try {
                while (handed < batchOfMessages.length && !disposed) {
                    const item = batchOfMessages[handed++];
                    try {
                        if ("run" in item) item.run();
                        else deliver(item.message);
                    } catch (err) {
                        // One message's failure is reported (window.onerror and the render trail still see it)
                        // without losing the messages after it.
                        queueMicrotask(() => {
                            throw err;
                        });
                    }
                    if (shouldYield?.()) break;
                }
            } finally {
                delivering = false;
                if (!disposed && handed < batchOfMessages.length) kept = batchOfMessages.slice(handed).concat(kept);
            }
            // What the messages produced lands in the same turn: one parse pass and one document write
            // per pane per frame, in one scheduler slot, not a second request that waits for another frame.
            try {
                afterHandOn?.(shouldYield);
            } finally {
                // A landing that throws is reported by the scheduler and ends this request: the tail still asks again.
                if (kept.length > 0 && !disposed) requestStreamFlush(schedulerId, handOn, rate, true);
            }
        });
        noteFlushDetail(`msgs=${handed} kept=${kept.length}`);
        return kept.length > 0;
    }

    return {
        push(message) {
            if (disposed) return;
            kept.push({ message });
            requestStreamFlush(schedulerId, handOn, rate);
        },
        after(run) {
            // Nothing kept, or already delivering (so the work comes from a message being parsed, in order): now.
            if (disposed || delivering || kept.length === 0) return run();
            kept.push({ run });
            requestStreamFlush(schedulerId, handOn, rate);
        },
        flushNow() {
            cancelStreamFlush(schedulerId);
            handOn();
        },
        size: () => kept.length,
        dispose() {
            disposed = true;
            kept = [];
            cancelStreamFlush(schedulerId);
        },
    };
}
