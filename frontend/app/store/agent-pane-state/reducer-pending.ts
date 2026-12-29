// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { AgentPaneCommand, AgentPaneState, ReducerResult } from "./types";

/** `PendingMessageFlushStarted`. */
export function onPendingMessageFlushStarted(state: AgentPaneState, command: Extract<AgentPaneCommand, { type: "PendingMessageFlushStarted" }>): ReducerResult {
    // Dispatched from useAgentCommands.ts's flushHeldMessages, right
    // before the actual deliverToBackend call — i.e. the moment
    // delivery genuinely begins, not merely "the turn that was
    // queued behind has ended." Codex P2 on PR #2970: an earlier
    // version of this fix set `flushing` unconditionally on TurnEnd,
    // which is wrong when flushHeldMessages bails without draining
    // (a still-pending controller refresh, useAgentCommands.ts
    // ~1433-1455) — the panel would claim "Sending — reaching the
    // agent any moment" (and hide the recall guidance) for a message
    // that hadn't actually started sending, possibly for as long as
    // the deferred refresh takes. Tying this to the real delivery
    // start instead means the entry only ever reads "Sending" when
    // that's genuinely true. No-op if the id isn't found (already
    // accepted/rejected/expired) or is already flushing.
    const entry = state.pending.find((m) => m.id === command.id);
    if (!entry || entry.flushing) return { state, events: [] };
    return {
        state: {
            ...state,
            pending: state.pending.map((m) =>
                m.id === command.id ? { ...m, flushing: true } : m,
            ),
        },
        events: [{ type: "pending-flush-started", id: command.id }],
    };
}

/** `PendingMessageDelivered`: srv answered the send of a held message with ok. No-op for an unknown id. */
export function onPendingMessageDelivered(state: AgentPaneState, command: Extract<AgentPaneCommand, { type: "PendingMessageDelivered" }>): ReducerResult {
    const entry = state.pending.find((m) => m.id === command.id);
    if (!entry || entry.delivered !== undefined) return { state, events: [] };
    return {
        state: {
            ...state,
            pending: state.pending.map((m) => (m.id === command.id ? { ...m, delivered: command.at } : m)),
        },
        events: [{ type: "pending-delivered", id: command.id }],
    };
}

/** `PendingMessageWaiting`: srv queued the message behind the agent's live process. No-op for an unknown id. */
export function onPendingMessageWaiting(state: AgentPaneState, command: Extract<AgentPaneCommand, { type: "PendingMessageWaiting" }>): ReducerResult {
    const entry = state.pending.find((m) => m.id === command.id);
    if (!entry || entry.waiting?.ahead === command.ahead) return { state, events: [] };
    return {
        state: {
            ...state,
            pending: state.pending.map((m) => (m.id === command.id ? { ...m, waiting: { ahead: command.ahead } } : m)),
        },
        events: [{ type: "pending-waiting", id: command.id, ahead: command.ahead }],
    };
}

/** `PendingMessageQueued`. */
export function onPendingMessageQueued(state: AgentPaneState, command: Extract<AgentPaneCommand, { type: "PendingMessageQueued" }>): ReducerResult {
    return {
        state: {
            ...state,
            pending: [
                ...state.pending,
                {
                    id: command.id,
                    text: command.text,
                    createdAt: command.at,
                    enqueuedWhileBusy: command.enqueuedWhileBusy,
                    ...(command.attachments?.length ? { attachments: command.attachments } : {}), ...(command.system ? { system: true } : {}),
                    ...(command.resend ? { resend: true } : {}),
                    ...(command.answerFor ? { answerFor: command.answerFor } : {}),
                },
            ],
        },
        events: [{ type: "pending-queued", id: command.id }],
    };
}

/** `PendingMessageAccepted`. */
export function onPendingMessageAccepted(state: AgentPaneState, command: Extract<AgentPaneCommand, { type: "PendingMessageAccepted" }>): ReducerResult {
    const wasPresent = state.pending.some((m) => m.id === command.id);
    if (!wasPresent) {
        return {
            state,
            events: [{ type: "pending-accepted", id: command.id, wasPresent: false }],
        };
    }
    // srv sends `ahead` once, when it queues a message. A queued message that is accepted left the queue, so each
    // message still waiting behind it has one fewer ahead.
    const leftTheQueue = !!state.pending.find((m) => m.id === command.id)?.waiting;
    return {
        state: {
            ...state,
            pending: state.pending
                .filter((m) => m.id !== command.id)
                .map((m) => (leftTheQueue && m.waiting && m.waiting.ahead > 0 ? { ...m, waiting: { ahead: m.waiting.ahead - 1 } } : m)),
        },
        events: [{ type: "pending-accepted", id: command.id, wasPresent: true }],
    };
}

/** `PendingMessageRejected`. */
export function onPendingMessageRejected(state: AgentPaneState, command: Extract<AgentPaneCommand, { type: "PendingMessageRejected" }>): ReducerResult {
    const wasPresent = state.pending.some((m) => m.id === command.id);
    if (!wasPresent) {
        return {
            state,
            events: [{ type: "pending-rejected", id: command.id, wasPresent: false }],
        };
    }
    return {
        state: {
            ...state,
            pending: state.pending.filter((m) => m.id !== command.id),
        },
        events: [{ type: "pending-rejected", id: command.id, wasPresent: true }],
    };
}

/** `PendingMessageExpired`. */
export function onPendingMessageExpired(state: AgentPaneState, command: Extract<AgentPaneCommand, { type: "PendingMessageExpired" }>, nowMs: number): ReducerResult {
    const entry = state.pending.find((m) => m.id === command.id);
    if (!entry) {
        return {
            state,
            events: [
                {
                    type: "pending-expired",
                    id: command.id,
                    queuedAt: 0,
                    ageMs: 0,
                    wasPresent: false,
                },
            ],
        };
    }
    // srv queued it behind the agent's running process and will deliver it: it is not lost, so its row stays
    // (ArrowUp still takes it back) until srv accepts or withdraws it.
    if (entry.waiting && !command.connectionLost) return { state, events: [] };
    return {
        state: {
            ...state,
            pending: state.pending.filter((m) => m.id !== command.id),
        },
        events: [
            {
                type: "pending-expired",
                id: command.id,
                queuedAt: entry.createdAt,
                ageMs: nowMs - entry.createdAt,
                wasPresent: true,
            },
        ],
    };
}

// ── Composer details / Log panel ──────────────────────────
export function onProviderWaiting(state: AgentPaneState, command: Extract<AgentPaneCommand, { type: "ProviderWaiting" }>): ReducerResult {
    if (state.lastEventMs == null) return { state, events: [] };
    const next: AgentPaneState = { ...state, lastEventMs: command.at };
    if (next.turnPhase.kind === "Streaming") {
        next.turnPhase = {
            ...next.turnPhase,
            lastEventMs: command.at,
            waitingReason: command.reason,
            retryAfterMs: command.retryAfterMs,
            retryAtMs: command.retryAfterMs != null ? command.at + command.retryAfterMs : null,
        };
    }
    return {
        state: next,
        events: [{ type: "provider-waiting", reason: command.reason }],
    };
}
