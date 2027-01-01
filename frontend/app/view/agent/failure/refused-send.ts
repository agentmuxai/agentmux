// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The message a pane's agent refused because the agent is open in another pane (`open_in_other_pane`).
 * A refused send is taken off the conversation, so without this the text would be gone once the
 * pane told the user why; Move here sends it, and the row shows what was not sent.
 *
 * AgentMux's own document and the person's message are kept apart: only the person's words ever go back to the box,
 * and each is sent again as what it is. A start-up document left behind that way goes ahead of the person's next message.
 * The note that carries an answer is kept apart too: its question is open again meanwhile (refused-answer.ts).
 *
 * Spec: docs/specs/SPEC_AGENT_SAME_PROCESS_DUPLICATE_PANE_RECOVERY_2026_10_01.md §4.5.
 */

import { createSignal, untrack } from "solid-js";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { readSession, writeSession } from "../reload-persistence";
import { STARTUP_HEADING_RE } from "../stream-parser";
import { answerNoteRefused, answerNoteSentAgain } from "./refused-answer";

interface RefusedSend {
    text: string;
    attachments: AttachmentRef[];
    /** Its connection closed before srv answered: it may have come. Only for a start-up document that is owed. */
    unconfirmed?: boolean;
    /** AgentMux's own message (the start-up document), sent by the pane on its behalf: a resend keeps that. */
    system?: boolean;
    /** The note of an answer or a decline: the tool use id of its question. */
    answerFor?: string;
}

/** Whether `error` is srv's refusal because the agent is open in another pane of this AgentMux. */
export function isOpenInOtherPaneError(error: string): boolean {
    return error.includes("already open in another pane (block ");
}

interface Kept {
    system?: RefusedSend;
    /** Notes that carry an answer, each on its own: one can be answered anew without the others. */
    answers?: RefusedSend[];
    own?: RefusedSend;
}

type Send = (text: string, attachments: AttachmentRef[], system?: boolean, resend?: boolean, answerFor?: string) => Promise<void>;

const [refused, setRefused] = createSignal<ReadonlyMap<string, Kept>>(new Map());

/** The person's kept words are also in the session's storage, which a reload of the window does not empty. */
const KEPT_KEY = "agentmux:refused-send:";

function update(blockId: string, change: (prev: ReadonlyMap<string, Kept>) => ReadonlyMap<string, Kept>): void {
    const before = untrack(refused);
    const after = setRefused(change);
    if (after !== before) writeSession(KEPT_KEY + blockId, after.get(blockId)?.own);
}

/** The person's message pane `blockId` had refused when its window was reloaded, taken once. A pane that is only mounted
 *  again still has it with its row. */
export function takeRefusedBeforeReload(blockId: string): RefusedSend | undefined {
    if (untrack(refused).has(blockId)) return undefined;
    const kept = readSession<RefusedSend>(KEPT_KEY + blockId);
    if (kept) writeSession(KEPT_KEY + blockId, undefined);
    return typeof kept?.text === "string" && Array.isArray(kept.attachments) ? kept : undefined;
}

const isSame = (kept: RefusedSend, text: string, attachments: AttachmentRef[]) =>
    kept.text === text && JSON.stringify(kept.attachments) === JSON.stringify(attachments);

/** What is kept of a pane, or nothing when no slot holds anything. */
function withKept(prev: ReadonlyMap<string, Kept>, blockId: string, kept: Kept): ReadonlyMap<string, Kept> {
    const next = new Map(prev);
    if (kept.own || kept.system || kept.answers?.length) next.set(blockId, kept);
    else next.delete(blockId);
    return next;
}

function rememberAnswer(blockId: string, send: RefusedSend, answerFor: string): void {
    update(blockId, (prev) => {
        const kept = prev.get(blockId) ?? {};
        const others = (kept.answers ?? []).filter((a) => a.answerFor !== answerFor);
        return withKept(prev, blockId, { ...kept, answers: [...others, send] });
    });
    answerNoteRefused(blockId, answerFor);
}

/** The question a kept note answers was answered or declined anew: that note is not sent any more. */
export function forgetRefusedAnswer(blockId: string, toolUseId: string): void {
    update(blockId, (prev) => {
        const kept = prev.get(blockId);
        if (!kept?.answers?.some((a) => a.answerFor === toolUseId)) return prev;
        return withKept(prev, blockId, { ...kept, answers: kept.answers.filter((a) => a.answerFor !== toolUseId) });
    });
}

export function rememberRefusedSend(blockId: string, send: RefusedSend): void {
    if (send.answerFor) return rememberAnswer(blockId, send, send.answerFor);
    const slot = send.system ? "system" : "own";
    update(blockId, (prev) => {
        // A second refusal adds to the first, so neither message is dropped; the kept message
        // resent and refused again stays as it is.
        const kept = prev.get(blockId) ?? {};
        const before = kept[slot];
        const merged =
            !before || isSame(before, send.text, send.attachments)
                ? send
                : { ...before, text: [before.text, send.text].join("\n\n"), attachments: [...before.attachments, ...send.attachments] };
        return new Map(prev).set(blockId, { ...kept, [slot]: merged });
    });
}

/** The person's message pane `blockId` last had refused, else an answer's note, else AgentMux's document, still waiting to be sent (reactive). */
export function refusedSendOf(blockId: string): RefusedSend | undefined {
    const kept = refused().get(blockId);
    return kept?.own ?? kept?.answers?.[0] ?? kept?.system;
}

/** The kept message is on its way again, so it is not kept meanwhile: a new refusal keeps it anew. Another message
 *  leaves what is kept where it is. */
export function takeKeptIfSending(blockId: string, text: string, attachments: AttachmentRef[]): void {
    update(blockId, (prev) => {
        const kept = prev.get(blockId);
        const slot = (["system", "own"] as const).find((s) => kept?.[s] && isSame(kept[s], text, attachments));
        if (!slot) return prev;
        return withKept(prev, blockId, { ...kept, [slot]: undefined });
    });
}

export function forgetRefusedSend(blockId: string): void {
    update(blockId, (prev) => {
        if (!prev.has(blockId)) return prev;
        const next = new Map(prev);
        next.delete(blockId);
        return next;
    });
}

/** Each pane's refused start-up document that no failure row offers any more. It is not shown, and not the box's. */
const owed = new Map<string, RefusedSend>();

/** The kept words are about to go back to the box: a start-up document kept beside them stays with the pane. */
export function oweStartupDocument(blockId: string): void {
    const document = refused().get(blockId)?.system;
    if (document && STARTUP_HEADING_RE.test(document.text)) owed.set(blockId, document);
}

/** `document` may have reached the agent: it is owed unless a session shows that it did (`owedDocumentOf`). */
export function oweUnconfirmedDocument(blockId: string, text: string, attachments: AttachmentRef[]): void {
    if (STARTUP_HEADING_RE.test(text)) owed.set(blockId, { text, attachments, system: true, unconfirmed: true });
}

/** The start-up document pane `blockId` still has to send, ahead of the person's next message. `hasSession`: the agent
 *  has begun one in this pane, which its start-up document does. */
export function owedDocumentOf(blockId: string, hasSession = false): RefusedSend | undefined {
    if (hasSession && owed.get(blockId)?.unconfirmed) owed.delete(blockId);
    return owed.get(blockId);
}

export function forgetOwedDocument(blockId: string): void {
    owed.delete(blockId);
}

/** A start-up document is on its way, this one or a newly written one: none is owed. */
export function noteSystemSend(blockId: string, text: string): void {
    if (STARTUP_HEADING_RE.test(text)) owed.delete(blockId);
}

/** All that is kept, AgentMux's document first and then the answers, and kept no more. Taken before any is sent: one going through would
 *  otherwise put the others back in the box. */
function takeAll(blockId: string): RefusedSend[] {
    const kept = refused().get(blockId);
    forgetRefusedSend(blockId);
    for (const a of kept?.answers ?? []) answerNoteSentAgain(blockId, a.answerFor!);
    return [kept?.system, ...(kept?.answers ?? []), kept?.own].filter((s): s is RefusedSend => !!s);
}

async function sendEach(list: RefusedSend[], send: Send): Promise<void> {
    for (const s of list) await (s.answerFor ? send(s.text, s.attachments, s.system, false, s.answerFor) : send(s.text, s.attachments, s.system));
}

/** Sends what pane `blockId` was refused, each as what it is; undefined when nothing is kept. */
export function sendRefused(blockId: string, send: Send): Promise<void> | undefined {
    const list = takeAll(blockId);
    return list.length > 0 ? sendEach(list, send) : undefined;
}

/** A sign-in made from the pane before any turn: what was refused meanwhile goes now, behind the start-up document. */
export async function sendAfterFirstSignIn(blockId: string, startup: () => unknown, send: Send): Promise<void> {
    const list = takeAll(blockId);
    // Unless the start-up document was refused too, it has not been written yet.
    if (!list.some((s) => s.system && !s.answerFor)) await startup();
    await sendEach(list, send);
}
