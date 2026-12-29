// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * usePendingMessageAcceptance — subscribes to `AgentMessageAccepted` and
 * promotes the matching pending-queue entry into a real `user_message`
 * document node. Pushes into the shared `StreamFlushQueue` rather than
 * dispatching/flushing independently — a second independent RAF/`batch()`
 * here would reintroduce the reconcileArrays/replaceChild crash documented
 * in RETRO_REPLACECHILD_CRASH_2026-06-06.md; see stream-flush-queue.ts's
 * module doc for the full rationale.
 *
 * Called directly from inside the caller's `onMount`, matching the
 * original inline placement. No-ops when `pendingMessages` is not
 * supplied.
 */

import { createEffect, onCleanup } from "solid-js";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import * as MOS from "@/app/store/mos";
import { trail } from "@/log/render-trail";
import { snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import type { AgentPaneModel } from "@/app/store/agent-pane-model";
import type { Accessor } from "solid-js";
import type { PendingMessage } from "../../../agent-model/state";
import type { UserMessageNode } from "../../../agent-model/types";
import { giveBackUnconfirmed, takeReturned } from "../failure/unconfirmed-send";
import { noteSrvHas, noteSrvHolds, noteSrvRuns, rememberOwnSend } from "../offline/own-send";
import { STARTUP_HEADING_RE } from "../stream-parser";
import type { StreamFlushQueue } from "../stream-flush-queue";
import { askSrvAfterReconnect } from "./ask-after-reconnect";

/** How long a delivered held message may wait for its acceptance event before the pane settles it itself. */
export const SETTLE_WITHOUT_EVENT_MS = 15_000;

interface UsePendingMessageAcceptanceOptions {
    blockId: string;
    model: AgentPaneModel;
    pendingMessages?: Accessor<PendingMessage[]>;
    queue: StreamFlushQueue;
    hasNodeId: (id: string) => boolean;
    addNodeId: (id: string) => void;
    /**
     * Called whenever this hook starts a new turn from the queue-drain path
     * (below). Wired to the message-list's `jumpToBottom` (re-engages
     * `stickToBottom` + scrolls to true bottom) so a turn that begins here —
     * a queued message the backend just picked up, not something typed into
     * THIS pane's own composer — still auto-follows. Without this, a user
     * who scrolled away earlier (even during a prior, unrelated turn) sees a
     * stale `stickToBottom=false` carry into a brand-new turn whose start
     * had nothing to do with their scroll action. `handleSendMessage`'s own
     * `onSent` callback already covers the composer-driven case; this covers
     * the one TurnStart site that didn't. See
     * REPORT_WORKING_STATE_REGRESSION_AND_STUCK_QUESTION_PANEL_2026_07_27.md's
     * scroll-follow-drift investigation, root cause #3.
     */
    onTurnStartFromQueue?: () => void;
    /**
     * Every acceptance, mid-turn ones included: the pending entry (and with
     * the last one, the pending-messages panel) leaves, which changes the
     * transcript's height under the user's own action. The one-way scroll path
     * treats it as a commit (SPEC_AGENT_PANE_ONE_WAY_FLOW_2026_10_07.md R3).
     */
    onPendingLeft?: () => void;
    /**
     * The text of each message promoted to a `user_message` node — for
     * `useAgentStream`'s echo ledger, which pairs it with the message's
     * transcript record (Phase 5a-4, `transcript-cursor.ts`).
     */
    onAccepted?: (text: string, nodeId: string) => void;
    /**
     * Places the transcript records the pane is still keeping (a hidden pane places them slowly). Run before a message
     * is taken: it comes after them, and the previous turn's end must not be read as the new turn's.
     */
    placeWaiting?: () => void;
}

export function usePendingMessageAcceptance(opts: UsePendingMessageAcceptanceOptions): void {
    if (!opts.pendingMessages) return;
    const getPending = opts.pendingMessages;

    // Subscribe to `agent-message-accepted`: when the backend picks
    // up a queued message, promote the matching entry out of the
    // pending zone into a real `user_message` document node. That
    // color shift (amber → accent blue) is the user's visible
    // "accepted" transition for the user.
    // `startTurn` false: the settle fallback, which acts on srv's answer long after the fact. The agent may have
    // finished meanwhile, and a turn it already ended must not be started again.
    const accept = (messageId: string, startTurn = true): void => {
            noteSrvRuns(opts.blockId, messageId);
            const pending = getPending().find((m) => m.id === messageId);
            if (!pending) {
                // Accepted event for an id we don't know about.
                // Can legitimately happen if the entry was already
                // promoted or the pane was re-mounted mid-queue.
                return;
            }
            opts.placeWaiting?.();
            // Reducer removes the entry + emits pending-accepted.
            opts.model.dispatchPane({
                type: "PendingMessageAccepted",
                id: messageId,
            });
            opts.onPendingLeft?.();
            // Queue-drain case: the prior turn ended (phase Done/Idle/
            // Disconnected) and the backend is now picking up the next
            // queued message. Re-enter Submitting so the working
            // animation re-activates.
            //
            // For idle sends (phase Submitting/Streaming/Interrupting),
            // TurnStart was already dispatched in handleSendMessage —
            // a second fire here regresses Streaming → Submitting and
            // re-arms the 30 s submit timeout unnecessarily.
            // See ANALYSIS_IDLE_SEND_RACE_2026_06_11 (never committed to this repo).
            const currentPhase = paneSnapshot(opts.blockId)?.turnPhase;
            const needsTurnStart =
                startTurn &&
                (currentPhase?.kind === "Done" ||
                    currentPhase?.kind === "Idle" ||
                    currentPhase?.kind === "Disconnected" ||
                    currentPhase == null);
            if (needsTurnStart) {
                trail("agent:dispatch:TurnStart", { messageId });
                opts.model.dispatchPane({ type: "TurnStart", at: Date.now(), content: pending.text });
                trail("agent:dispatch:TurnStart:done", { messageId });
                opts.onTurnStartFromQueue?.();
            }
            // Append as a normal user_message so it joins the conversation
            // stream. Keeps the same id so the new node ties back to the entry.
            // The optimistic-acceptance path goes through the
            // same `handleSendMessage` pipeline as the startup
            // injection (see agent-view.tsx `onReadyFn`). Apply
            // the same heuristic here as in the stream-parser
            // so the startup payload is flagged on first
            // render — otherwise UserMessageBlock would render
            // it as a regular user message (the full Markdown
            // wall, not the collapsed summary).
            // Codex P1 round 2 on PR #1020.
            // A message sent again (a Retry) is the conversation's already: taken off the queue, it adds no node.
            if (pending.resend) return;
            rememberOwnSend(opts.blockId, pending); // What a retry of this turn may send again (own-send.ts).
            const node: UserMessageNode = {
                type: "user_message",
                id: pending.id,
                message: pending.text,
                timestamp: Date.now(),
                isStartup: STARTUP_HEADING_RE.test(pending.text),
                ...(pending.attachments?.length ? { attachments: pending.attachments } : {}),
                ...(pending.system ? { system: true } : {}),
            };
            if (!opts.hasNodeId(node.id)) {
                opts.addNodeId(node.id);
                opts.queue.pushNewNode(node);
                opts.queue.scheduleFlush();
                // After the push: when the record's echo came first, the
                // ledger re-keys the row at once, and the row must already be
                // where the re-key looks for it (the flush queue).
                opts.onAccepted?.(pending.text, node.id);
            }
    };
    const acceptedUnsub = onMuxEvent(
        WpsEvent.AgentMessageAccepted,
        (data) => {
            if (!data.message_id) return;
            noteSrvHas(data.message_id);
            accept(data.message_id);
        },
        MOS.makeORef("block", opts.blockId),
    );
    onCleanup(() => acceptedUnsub());

    settleDeliveredWithoutEvent(opts.blockId, getPending, accept);

    followSrvQueue(opts.blockId, opts.model, getPending);

    askAfterReconnect(opts, getPending, accept);
}

/** What srv published of the pane's messages while the connection was down is asked for (ask-after-reconnect.ts). */
function askAfterReconnect(
    opts: UsePendingMessageAcceptanceOptions,
    getPending: Accessor<PendingMessage[]>,
    accept: (messageId: string, startTurn: boolean) => void,
): void {
    const unlist = (id: string) => {
        // Not `Rejected`, after which what sends by itself would send it again: it is in a box or a draft now.
        opts.model.dispatchPane({ type: "PendingMessageExpired", id, connectionLost: true });
        opts.onPendingLeft?.();
    };
    askSrvAfterReconnect({
        blockId: opts.blockId,
        pending: getPending,
        // As the settle fallback: the turn may be over by now.
        accepted: (id) => accept(id, false),
        waiting: (id, ahead) => opts.model.dispatchPane({ type: "PendingMessageWaiting", id, ahead }),
        returned: (message) => {
            unlist(message.id);
            takeReturned(opts.blockId, message);
        },
        moved: unlist,
        unconfirmed: (message) => {
            // Not `Rejected`, which says that it did not go: whatever sends by itself would send it again.
            opts.model.dispatchPane({ type: "PendingMessageExpired", id: message.id, connectionLost: true });
            opts.onPendingLeft?.();
            giveBackUnconfirmed(opts, message);
        },
    });
}

/**
 * srv holds a message while the agent's process is alive (a turn running, or only a command the model sent to the
 * background): it says so, and how many messages are ahead, so the panel doesn't promise "any moment". Said of a
 * message already in the conversation, its turn could not start, and srv holds it (own-send.ts).
 */
function followSrvQueue(blockId: string, model: AgentPaneModel, getPending: Accessor<PendingMessage[]>): void {
    const queuedUnsub = onMuxEvent(WpsEvent.AgentMessageQueued, (data) => {
        if (!data.message_id) return;
        noteSrvHas(data.message_id);
        if (!getPending().some((m) => m.id === data.message_id)) return noteSrvHolds(blockId, data.message_id);
        model.dispatchPane({ type: "PendingMessageWaiting", id: data.message_id, ahead: data.ahead });
    }, MOS.makeORef("block", blockId));
    onCleanup(() => queuedUnsub());
}

/**
 * A held message is sent with no expiry, so if its acceptance event never reaches the pane (the srv log shows it
 * published) the "Sending" row would stay for good. srv publishes the acceptance before it answers the send, so a
 * delivered entry still here, and not waiting behind the agent's process, is settled the way the event would have.
 */
function settleDeliveredWithoutEvent(
    blockId: string,
    getPending: Accessor<PendingMessage[]>,
    accept: (messageId: string, startTurn: boolean) => void,
): void {
    const timers = new Map<string, ReturnType<typeof setTimeout>>();
    createEffect(() => {
        const live = new Set<string>();
        for (const m of getPending()) {
            if (m.delivered === undefined || m.waiting) continue;
            live.add(m.id);
            if (timers.has(m.id)) continue;
            const wait = Math.max(0, m.delivered + SETTLE_WITHOUT_EVENT_MS - Date.now());
            timers.set(
                m.id,
                setTimeout(() => {
                    timers.delete(m.id);
                    const still = getPending().find((p) => p.id === m.id);
                    if (!still || still.waiting) return;
                    trail("agent:pending:settled-without-event", { messageId: m.id });
                    // In the host log (`[fe]`), so the next time the event is lost there is a line to find it by.
                    console.warn(
                        `[pending] pane=${blockId.slice(0, 7)} message=${m.id} settled ${Date.now() - (m.delivered ?? 0)}ms after srv answered: the acceptance event never reached the pane`,
                    );
                    accept(m.id, false);
                }, wait),
            );
        }
        for (const [id, timer] of timers) {
            if (live.has(id)) continue;
            clearTimeout(timer);
            timers.delete(id);
        }
    });
    onCleanup(() => timers.forEach((timer) => clearTimeout(timer)));
}
