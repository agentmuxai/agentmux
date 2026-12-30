// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A floating pane is a window of its own: its unsaved Editor text lives only in its page, and the pane goes with the last
 * window. So the window that is closing asks such a pane to put its question, in its own Editor, and waits. The two pages
 * talk through the pane's window record: the closing window writes an ask there, the pane writes its answer.
 */

import { createEffect, createRoot } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { makeORef } from "@/app/store/mos";
import { ObjectService } from "@/app/store/services";
import { confirmClosingUnsaved, unsavedBlocks } from "@/app/view/editor/editor-unsaved";
import { revealForQuestion } from "@/app/view/editor/editor-unsaved-reveal";
import { forgetUnsavedTextForClose } from "@/app/view/editor/editor-unsaved-text";
import { atoms, getApi, openFloatingPaneEntriesAtom, pushNotification } from "@/store/global";

export const CLOSE_ASK_META = "window:closeask";
export const CLOSE_ANSWER_META = "window:closeanswer";
/** Written once nothing can cancel the close; taken off again if the window stays after all. */
export const CLOSE_GOING_META = "window:closegoing";

interface CloseAnswer {
    ask: number;
    answer: "asking" | "go" | "stay" | "forgotten";
}

/** How long a pane has to say it got the ask. The person then has as long as they like. */
const HEARD_WITHIN_MS = 5000;
const LOOK_EVERY_MS = 250;

async function writeMeta(windowId: string, meta: Record<string, unknown>): Promise<void> {
    await ObjectService.UpdateObjectMeta(makeORef("window", windowId), meta as MetaType);
}

async function answerTo(windowId: string, ask: number): Promise<CloseAnswer["answer"] | null> {
    try {
        const win = await ObjectService.GetObject(makeORef("window", windowId));
        const answer = (win?.meta as Record<string, unknown> | undefined)?.[CLOSE_ANSWER_META] as CloseAnswer | undefined;
        return answer?.ask === ask ? answer.answer : null;
    } catch (e) {
        console.warn("[floating-unsaved] couldn't read a floating pane's answer", e);
        return null;
    }
}

/** True when the pane lets the close go ahead. False too once `replaced` says a later close has taken over. */
async function askPane(label: string, windowId: string, replaced: () => boolean): Promise<boolean> {
    const ask = Date.now();
    let heard = false;
    try {
        await writeMeta(windowId, { [CLOSE_ASK_META]: ask });
        await getApi().focusWindow(label);
    } catch (e) {
        console.warn("[floating-unsaved] couldn't ask a floating pane", e);
    }
    for (;;) {
        const answer = await answerTo(windowId, ask);
        if (replaced()) return false;
        if (answer === "go") return true;
        if (answer === "stay") return false;
        heard ||= answer === "asking";
        // The pane was closed meanwhile: its own close asked about its text.
        if (!openFloatingPaneEntriesAtom().some((p) => p.label === label)) return true;
        if (!heard && Date.now() - ask >= HEARD_WITHIN_MS) {
            sayItDidNotAnswer();
            return false;
        }
        await new Promise((resolve) => setTimeout(resolve, LOOK_EVERY_MS));
    }
}

function sayItDidNotAnswer(): void {
    pushNotification({
        icon: "triangle-exclamation",
        title: t("windowClose.floatingSilentTitle"),
        message: t("windowClose.floatingSilent"),
        timestamp: new Date().toISOString(),
        type: "warning",
        expiration: Date.now() + 15000,
    });
}

/** How long a pane has to say it forgot its discarded text; the close goes on either way. */
const FORGOTTEN_WITHIN_MS = 1000;

/**
 * The last window is going, every question answered: each floating pane that was asked stops keeping the text that was
 * discarded, which the host's close of it would leave stored. Returns what to call if the window stays after all.
 */
export async function forgetFloatingUnsaved(unsavedIn: (windowId: string) => Promise<number | null>): Promise<() => Promise<void>> {
    const going = Date.now();
    const told: string[] = [];
    const tell = async (windowId: string): Promise<void> => {
        if ((await unsavedIn(windowId)) === 0) return;
        try {
            await writeMeta(windowId, { [CLOSE_GOING_META]: going });
            told.push(windowId);
            while (Date.now() - going < FORGOTTEN_WITHIN_MS && (await answerTo(windowId, going)) !== "forgotten") {
                await new Promise((resolve) => setTimeout(resolve, 50));
            }
        } catch (e) {
            console.warn("[floating-unsaved] couldn't tell a floating pane the window is going", e);
        }
    };
    await Promise.all(openFloatingPaneEntriesAtom().flatMap(({ windowId }) => (windowId ? [tell(windowId)] : [])));
    return async () => {
        await Promise.all(told.map((windowId) => writeMeta(windowId, { [CLOSE_GOING_META]: null }).catch(console.warn)));
    };
}

/** Counts the closes. A later one takes over: it asks afresh, so a pane that lost the question (it reloaded) can't hold the window. */
let closes = 0;

/**
 * Before the last window closes: ask each floating pane that holds unsaved text, one at a time. True when the close may go
 * ahead. `unsavedIn` reads how many files a window holds unsaved, null when it can't tell (the pane is then asked).
 */
export async function confirmFloatingUnsaved(unsavedIn: (windowId: string) => Promise<number | null>): Promise<boolean> {
    const mine = ++closes;
    const replaced = () => mine !== closes;
    for (const { label, windowId } of openFloatingPaneEntriesAtom()) {
        // No window record yet: its page is not up, so it holds nothing typed.
        if (!windowId || (await unsavedIn(windowId)) === 0) continue;
        if (replaced() || !(await askPane(label, windowId, replaced))) return false;
    }
    return !replaced();
}

let answering: (() => void) | null = null;

/** The pane's side: put this window's Editors' questions when its record asks, and forget the discarded text once the
 *  window that asked is going. Once per page; returns the stop. */
export function answerCloseAsks(windowId: string): () => void {
    if (answering) return answering;
    // An ask left on the record from before this page was up is nobody's question now.
    let last = Date.now();
    const answer = async (ask: number): Promise<void> => {
        const say = (said: CloseAnswer["answer"]) => writeMeta(windowId, { [CLOSE_ANSWER_META]: { ask, answer: said } });
        try {
            await say("asking");
            await say((await confirmClosingUnsaved(unsavedBlocks(), revealForQuestion)) ? "go" : "stay");
        } catch (e) {
            console.warn("[floating-unsaved] couldn't answer a close ask", e);
        }
    };
    const started = last;
    let stays: (() => void) | undefined;
    const dispose = createRoot((stop) => {
        createEffect(() => {
            const going = (atoms.muxWindow()?.meta as Record<string, unknown> | undefined)?.[CLOSE_GOING_META];
            if (typeof going !== "number") {
                stays?.();
                stays = undefined;
            } else if (going > started && !stays) {
                stays = forgetUnsavedTextForClose();
                writeMeta(windowId, { [CLOSE_ANSWER_META]: { ask: going, answer: "forgotten" } }).catch(console.warn);
            }
        });
        createEffect(() => {
            const ask = (atoms.muxWindow()?.meta as Record<string, unknown> | undefined)?.[CLOSE_ASK_META];
            if (typeof ask !== "number" || ask <= last) return;
            last = ask;
            void answer(ask);
        });
        return stop;
    });
    answering = () => {
        dispose();
        answering = null;
    };
    return answering;
}
