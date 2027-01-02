// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What becomes of the messages a pane still holds ("Queued") when the pane, its window or its page goes away. The queue
 * lives only in the page, so without this they were dropped unsent and unsaid. Each one is taken off the queue first, so
 * it has one owner, and then:
 *
 * - the agent keeps running: it is sent now, and joins the turn under way. A pane moved to another tab is such a case
 *   whatever the setting says, and the newer pane is already there;
 * - the agent ends with the pane, or it can't be sent (a refused sign-in, a send that fails, a pane that has moved to
 *   another agent): it goes into that agent's message box;
 * - the agent is being shut down, from here or elsewhere: nothing sent would be read, so it goes into the box too;
 * - the page reloads: nothing can be waited for, so it is stored in the page and the new one puts it in the box.
 */

import { snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import { turnToJoin } from "@/app/store/agent-pane-state/turn-ledger";
import { isAuthFailure, workingFromPhase, type AgentPaneState, type PaneFailure } from "@/app/store/agent-pane-state/types";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { settingsAtom } from "@/store/config-signals";
import * as MOS from "@/app/store/mos";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { getPaneModel, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { flushAgentDraft, historyAgentId } from "../agent-input-history";
import { joinDraft, restoreToComposer } from "../composer-restore";
import { getComposerDraft, readSession, setComposerDraft, writeSession } from "../reload-persistence";
import { rollbackAgentActivitySummary } from "./useAgentActivitySummary";
import { isConnectionLost } from "@/app/store/connection-lost";
import { addWSCloseHandler, globalWS } from "@/app/store/ws";
import { answerNoteRefused } from "../failure/refused-answer";
import { giveBackUnconfirmed } from "../failure/unconfirmed-send";
import { isFollowed } from "../offline/held-sends";
import { sendEnds, sendStarts } from "../offline/own-send";
import { dropQueuedCopy } from "./queued-copy";
import { forgetOwed, owe, putBackUnsent, saveOwed, saveUnsent, type OwedDraft, type UnsentMessage } from "../shutdown/return-unsent";
import { shutdownLogFor } from "../shutdown/shutdown-log";
import { keepsRunningSetting } from "../shutdown/keeps-running-text";

/** A message typed while the agent was busy (or an idle send waiting on a deferred refresh), until it is delivered. */
export interface HeldMessage {
    id: string;
    text: string;
    authWasKnownBadAtQueueTime: boolean;
    /**
     * A live "auth" failure the caller captured before its TurnStart
     * cleared `state.failure` (idle-send hold only).
     * authWasKnownBadAtQueueTime can't carry it: a mid-turn 401/403
     * never sets canRetry/loginWaiting. Without it, an item whose
     * deferred refresh then FAILS is delivered to the bad credential.
     * Re-dispatched on rejection so the login banner returns (#2338).
     */
    authFailureToPreserve: PaneFailure | null;
    /**
     * True only for the idle-send hold, whose caller (handleSendMessage)
     * already dispatched an optimistic TurnStart; the busy-path hold
     * never did. On rejection this says whether to roll that TurnStart
     * back, or the pane stays "Working…" forever (#2338).
     */
    initiatedTurnOptimistically: boolean;
    /** The block's `agentId` when the message was typed. */
    agent?: string;
}

/** The parts of the pane's hook that leaving needs: its options and its state. */
interface PaneOptions {
    blockId: string;
    model: AgentPaneModel;
    block: () => { meta?: Record<string, unknown> } | undefined;
}

interface PaneState {
    heldQueue: HeldMessage[];
    attachmentsByMessage: Map<string, AttachmentRef[]>;
    systemMessages: Pick<Map<string, string | undefined>, "has" | "get" | "delete">;
    resendMessages: Set<string>;
    inFlightHeldFlush: Promise<void> | null;
    controllerRefreshPendingUntilIdle: boolean;
}

interface Pane {
    opts: PaneOptions;
    s: PaneState;
}

/** A held message taken off its pane, with what the pane knew about it. */
interface Taken {
    item: HeldMessage;
    attachments?: AttachmentRef[];
    system: boolean;
    resend: boolean;
    /** The note of an answer or a decline: the tool use id of its question. */
    answerFor?: string;
    /** Kept for its agent's draft, until the agent has it or the draft does. */
    owed?: OwedDraft;
}

/** How long a closing window waits for its panes' messages: it closes whether or not srv answers. */
const CLOSE_WAIT_MS = 5_000;
const RELOAD_KEY = "agentmux:held-at-reload:";

const panes = new Set<Pane>();
/** What the panes already gone are still putting away: a closing window waits for this too. */
const leaving = new Set<Promise<unknown>>();
/** Blocks srv has said it is shutting down, wherever the close was asked for. */
const ending = new Set<string>();
/** What the panes being put away keep if the connection closes while they wait. */
const onCut = new Set<() => void>();
let watchingCut = false;

/** Whether the agent of `blockId` is being shut down: this pane has asked for it, or srv says so. */
export function agentEnding(blockId: string): boolean {
    const log = shutdownLogFor(blockId);
    return ending.has(blockId) || (!!log && !log.error);
}

/** The turn a held message joins. A stop ends the turn, so what was held during it starts a new one. `snap`: the state
 *  of the pane that holds it, where that is no longer the block's. */
export function joinsTurnOf(
    blockId: string,
    item: HeldMessage,
    snap: Pick<AgentPaneState, "turnPhase" | "turnLedger"> | null | undefined = paneSnapshot(blockId)
): number | undefined {
    const phase = snap?.turnPhase;
    const stopped = phase?.kind === "Interrupting" || (phase?.kind === "Done" && phase.outcome !== "completed");
    return item.initiatedTurnOptimistically || stopped ? undefined : turnToJoin(snap?.turnLedger);
}

/**
 * Watch over what a pane holds. The answer is its cleanup, to run before the queue is cleared: a pane that is closed,
 * moved or rebuilt hands its messages on. A pane that mounts after a reload gets back what the old page held. `resume`
 * sends what was kept back for a shutdown that then failed.
 */
export function registerHeldPane(opts: PaneOptions, s: PaneState, resume: () => void): () => void {
    const pane = { opts, s };
    panes.add(pane);
    const unsubscribe = onMuxEvent(WpsEvent.AgentShutdown, (data) => {
        if ((data as { step?: string }).step !== "error") return void ending.add(opts.blockId);
        ending.delete(opts.blockId);
        resume();
    }, MOS.makeORef("block", opts.blockId));
    const kept = readSession<Array<UnsentMessage & { id: string }>>(RELOAD_KEY + opts.blockId);
    if (kept) {
        writeSession(RELOAD_KEY + opts.blockId, undefined);
        for (const { id } of kept) dropQueuedCopy(opts.blockId, id);
        void putBackUnsent(opts.blockId, { agentId: null, messages: kept.map(({ id: _id, ...message }) => message) });
    }
    return () => {
        panes.delete(pane);
        unsubscribe?.();
        const over = agentEnding(opts.blockId);
        ending.delete(opts.blockId);
        // A newer pane on the block: this one only moved to another tab, and its agent stays with it.
        const current = getPaneModel(opts.blockId);
        const newer = current && current !== opts.model ? current : undefined;
        if (newer) showOn(newer, opts.model, s.heldQueue);
        if (s.heldQueue.length === 0) return;
        const settings = settingsAtom() as Record<string, unknown> | null | undefined;
        const keeps = !over && (!!newer || keepsRunningSetting(settings?.["agents:always_available"]));
        const done = settle(pane, keeps, true, newer).finally(() => leaving.delete(done));
        leaving.add(done);
    };
}

/**
 * A pane draws a sent message only from its own queue, so a moved pane's messages still to be accepted are put on the
 * newer one: those it holds, and those srv holds behind the agent.
 */
function showOn(newer: AgentPaneModel, older: AgentPaneModel, held: HeldMessage[]): void {
    for (const m of older.state.pending) {
        if (!m.waiting && !held.some((item) => item.id === m.id)) continue;
        const { id, text, createdAt: at, enqueuedWhileBusy, attachments, system, resend, answerFor, waiting } = m;
        newer.dispatchPane({ type: "PendingMessageQueued", id, text, at, enqueuedWhileBusy, attachments, system, resend, answerFor }, "system");
        if (waiting) newer.dispatchPane({ type: "PendingMessageWaiting", id, ahead: waiting.ahead }, "system");
    }
}

/**
 * This window is about to close: deal with what its panes hold while the page can still wait for an answer. Call what
 * this returns if the window stays after all, to have what went to a message box back in the pane's.
 */
export async function settleHeldForClose(keepsRunning: boolean): Promise<() => Promise<void>> {
    const boxed: Array<[string, UnsentMessage[]]> = [];
    const all = [...panes].map(async (pane) => {
        const messages = await settle(pane, keepsRunning && !agentEnding(pane.opts.blockId), false);
        if (messages.length > 0) boxed.push([pane.opts.blockId, messages]);
    });
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tooLong = new Promise<void>((resolve) => (timer = setTimeout(resolve, CLOSE_WAIT_MS)));
    await Promise.race([Promise.allSettled([...all, ...leaving]), tooLong]);
    clearTimeout(timer);
    return async () => {
        for (const [blockId, messages] of boxed) await putBackUnsent(blockId, { agentId: null, messages });
    };
}

/** Send or keep everything `pane` holds. The answer is what went to a message box. `rebuilt`: the pane is going but its
 *  window stays, so the same block may show again. `newer`: the pane that already shows the block, after a move. */
async function settle(pane: Pane, keepsRunning: boolean, rebuilt: boolean, newer?: AgentPaneModel): Promise<UnsentMessage[]> {
    const { opts, s } = pane;
    const rows = newer ?? opts.model; // where the messages are listed as still to be accepted
    if (s.heldQueue.length === 0) return [];
    // Read and taken before any wait: the pane may be gone after one, and a message taken here is nobody else's.
    const agentNow = opts.block()?.meta?.["agentId"];
    // The pane's own state, not the block's: a moved pane's block already answers for the newer one.
    const snap = opts.model.state;
    const turn = { turnPhase: snap.turnPhase, turnLedger: snap.turnLedger };
    const idle = !workingFromPhase(turn.turnPhase);
    const refreshPending = s.controllerRefreshPendingUntilIdle;
    const draining = s.inFlightHeldFlush;
    const taken: Taken[] = s.heldQueue.splice(0).map((item) => ({
        item,
        attachments: s.attachmentsByMessage.get(item.id),
        system: s.systemMessages.has(item.id),
        answerFor: s.systemMessages.get(item.id),
        resend: s.resendMessages.has(item.id),
    }));
    for (const { item } of taken) {
        s.attachmentsByMessage.delete(item.id);
        s.systemMessages.delete(item.id);
        s.resendMessages.delete(item.id);
    }
    const waiting = new Set(taken);
    const stopWatching = newer ? undefined : whileCut(() => oweAll(opts.blockId, [...waiting], agentNow));

    let open = keepsRunning && !isAuthFailure(snap.failure);
    const unsent: Taken[] = [];
    try {
        await draining;
        for (const held of taken) {
            const { item } = held;
            const sameAgent = agentNow === undefined || item.agent === undefined || agentNow === item.agent;
            // As the drain: never to a sign-in known to be bad, nor to a controller still waiting to be replaced.
            const bad = item.authWasKnownBadAtQueueTime || item.authFailureToPreserve !== null;
            const stale = refreshPending && (idle || item.initiatedTurnOptimistically);
            let sending: Sending | undefined;
            if (open && sameAgent && !bad && !stale) {
                sending = await send(opts, held, turn, rows);
                if (sending === "sent") {
                    waiting.delete(held);
                    forgetOwed(held.owed);
                    continue;
                }
                open = false; // nothing overtakes the one that failed
            }
            if (item.initiatedTurnOptimistically) {
                opts.model.dispatchPane({ type: "TurnStartFailed" }, "system");
                rollbackAgentActivitySummary(opts.blockId);
            }
            if (held.answerFor) answerNoteRefused(opts.blockId, held.answerFor);
            if (sending !== "lost") {
                rows.dispatchPane({ type: "PendingMessageRejected", id: item.id });
                unsent.push(held);
                continue;
            }
            // Not `Rejected`, which says that it did not go: whatever sends by itself would send it again.
            rows.dispatchPane({ type: "PendingMessageExpired", id: item.id, connectionLost: true });
            // The pane that shows this agent now says that it is not confirmed, and takes the words back.
            if (newer && sameAgent && !isFollowed(item.id)) {
                giveBackUnconfirmed({ blockId: opts.blockId, model: newer }, { id: item.id, text: item.text, attachments: held.attachments, system: held.system });
            } else if (!isFollowed(item.id)) {
                unsent.push(held);
                continue;
            }
            waiting.delete(held);
            forgetOwed(held.owed);
        }
    } finally {
        stopWatching?.();
    }
    return box(opts.blockId, unsent, agentNow, rebuilt, !!newer);
}

/**
 * With the connection down nothing leaves the window, and a reload would take what waits in it. Runs `keep` for that:
 * now if it is down, and each time it closes until the answer is called, as a send of an earlier message can still be
 * waited for.
 */
function whileCut(keep: () => void): () => void {
    if (!watchingCut) {
        watchingCut = true;
        addWSCloseHandler(() => onCut.forEach((run) => run()));
    }
    if (globalWS?.open === false) keep();
    onCut.add(keep);
    return () => void onCut.delete(keep);
}

/**
 * Without the pane's runtime args: the message joins a turn already started with them.
 *
 * AgentMux's start-up text is sent like the rest. A fresh agent with no session id can get it twice, as the next pane
 * queues it again in that first turn: dropping this copy could leave the agent with none if the window closes for good.
 */
async function send(
    opts: PaneOptions,
    { item, attachments, system, resend }: Taken,
    turn: Pick<AgentPaneState, "turnPhase" | "turnLedger">,
    rows: AgentPaneModel
): Promise<Sending> {
    const joinsTurn = joinsTurnOf(opts.blockId, item, turn);
    sendStarts(item.id);
    try {
        await RpcApi.AgentInputCommand(TabRpcClient, {
            blockid: opts.blockId,
            message: item.text,
            message_id: item.id,
            ...(attachments?.length ? { attachments } : {}),
            ...(system ? { system: true } : {}),
            ...(resend ? { resend: true } : {}),
            ...(joinsTurn != null ? { joins_turn: joinsTurn } : {}),
            ...(item.initiatedTurnOptimistically ? {} : { held: true }),
        });
        sendEnds(item.id);
    } catch (e) {
        console.warn("[held-on-leaving] couldn't send a held message", e);
        const srvHasIt = sendEnds(item.id);
        if (!isConnectionLost(e)) return "refused";
        if (!srvHasIt) return "lost";
    }
    rows.dispatchPane({ type: "PendingMessageDelivered", id: item.id, at: Date.now() });
    return "sent";
}

/** `lost`: the connection closed before srv answered, so nobody knows whether it went. */
type Sending = "sent" | "refused" | "lost";

/** Keep the person's messages for the drafts of the agents they were typed to. */
function oweAll(blockId: string, held: Taken[], agentNow: unknown): void {
    for (const h of held) {
        if (h.system) continue;
        h.owed ??= owe(blockId, historyAgentId({ agentId: h.item.agent ?? agentNow }), { text: h.item.text, attachments: h.attachments });
    }
}

/** Into the message box of the agent each was typed to; AgentMux's own messages are not the person's to send again. */
async function box(
    blockId: string,
    unsent: Taken[],
    agentNow: unknown,
    rebuilt: boolean,
    moved: boolean
): Promise<UnsentMessage[]> {
    const boxed: UnsentMessage[] = [];
    // The newer pane's box has read the agent's draft already, so a message of this agent goes into the box itself.
    const toBox = (item: HeldMessage) => moved && (item.agent === undefined || item.agent === agentNow);
    // All of them now: each waits for those before it.
    oweAll(blockId, unsent.filter((h) => !toBox(h.item)), agentNow);
    for (const { item, attachments, system, owed } of unsent) {
        if (system) continue;
        const message = { text: item.text, ...(attachments?.length ? { attachments } : {}) };
        dropQueuedCopy(blockId, item.id);
        if (toBox(item)) {
            await putBackUnsent(blockId, { agentId: null, messages: [message] });
            continue;
        }
        const agentId = historyAgentId({ agentId: item.agent ?? agentNow });
        if (agentId) await flushAgentDraft(agentId);
        const saved = owed ? await saveOwed(owed) : await saveUnsent({ agentId, messages: [message] });
        // Kept with the draft too: a window that stays has them taken out of it again.
        const draftOf = saved.kept_files && agentId ? agentId : undefined;
        // No agent to keep it for, or srv would not take it: the pane's own box, so it is not lost.
        if (saved.returned_typed === 0) {
            restoreToComposer(blockId, item.text);
            // The words are in the pane's box already: only the files are left to put back if the window stays.
            if (attachments?.length) boxed.push({ text: "", attachments, draftOf });
        } else {
            // A block that shows again reads its own draft before the agent's, so half-typed text would hide it.
            const local = rebuilt ? getComposerDraft(blockId) : undefined;
            if (local) setComposerDraft(blockId, joinDraft(local, item.text));
            boxed.push({ ...message, draftOf });
        }
    }
    return boxed;
}

if (typeof window !== "undefined") {
    window.addEventListener("pagehide", () => {
        for (const { opts, s } of panes) {
            const messages = s.heldQueue
                .splice(0)
                .filter((item) => !s.systemMessages.has(item.id))
                // srv's copy stays: a quit closes the page with this too, and that copy is what is left then.
                .map((item) => ({ id: item.id, text: item.text, attachments: s.attachmentsByMessage.get(item.id) }));
            if (messages.length > 0) writeSession(RELOAD_KEY + opts.blockId, messages);
        }
    });
}
