// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PaneFailure, TurnPhase } from "@/app/store/agent-pane-state/types";
import { createRoot, createSignal } from "solid-js";
import { createStore } from "solid-js/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "./refused-send";
import { useKeptSendReturn } from "./useKeptSendReturn";

const BLOCK = "kept-return";
const signInRow = { data: { code: "auth", title: "t", detail: "", retryable: true }, at: 1 } as PaneFailure;

/** A pane that reads as signed out, with the sign-in row showing. */
function mount() {
    const [canRetry, setCanRetry] = createSignal(true);
    const [loginWaiting, setLoginWaiting] = createSignal(false);
    const [state, setState] = createStore<{ failure: PaneFailure | null; turnPhase: TurnPhase }>({
        failure: signInRow,
        turnPhase: { kind: "Idle" },
    });
    const dispose = createRoot((dispose) => {
        useKeptSendReturn({ blockId: BLOCK, canRetry, loginWaiting, paneModel: { state } as never });
        return dispose;
    });
    /** A sign-in made somewhere else: the pane reads signed in and its row goes, with no Retry and no Dismiss. */
    const signedInElsewhere = () => {
        setCanRetry(false);
        setState("failure", null);
    };
    return { dispose, setState, setCanRetry, setLoginWaiting, signedInElsewhere };
}

const keep = (text: string) => rememberRefusedSend(BLOCK, { text, attachments: [] });
const wait = () => vi.advanceTimersByTimeAsync(3_000);

describe("useKeptSendReturn", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => {
        vi.useRealTimers();
        forgetRefusedSend(BLOCK);
        setComposerDraft(BLOCK, "");
    });

    it("gives a message back when the sign-in was made somewhere else", async () => {
        keep("are you there");
        const pane = mount();
        await wait();
        expect(refusedSendOf(BLOCK)?.text).toBe("are you there");
        pane.signedInElsewhere();
        await wait();
        expect(getComposerDraft(BLOCK)).toBe("are you there");
        expect(refusedSendOf(BLOCK)).toBeUndefined();
        pane.dispose();
    });

    // A sign-in that was dismissed or cancelled leaves no row, with the pane still reading signed out.
    it("gives a message back when no row is left, signed in or not", async () => {
        keep("held with no row");
        const pane = mount();
        pane.setState("failure", null);
        await wait();
        expect(getComposerDraft(BLOCK)).toBe("held with no row");
        pane.dispose();
    });

    it("gives two messages back together, after what was typed since", async () => {
        const pane = mount();
        keep("one");
        keep("two");
        setComposerDraft(BLOCK, "typed since");
        pane.signedInElsewhere();
        await wait();
        expect(getComposerDraft(BLOCK)).toBe("typed since\n\none\n\ntwo");
        pane.dispose();
    });

    it("waits while a row, a login or a send can still deal with the message", async () => {
        keep("held");
        const pane = mount();
        pane.setCanRetry(false);
        pane.setState("failure", { data: { code: "spawn_failure" }, at: 2 } as PaneFailure);
        await wait();
        pane.setLoginWaiting(true);
        pane.setState("failure", null);
        await wait();
        pane.setState("turnPhase", { kind: "Submitting", submittedAt: 1, pendingContent: "x" });
        pane.setLoginWaiting(false);
        await wait();
        expect(refusedSendOf(BLOCK)?.text).toBe("held");
        expect(getComposerDraft(BLOCK) ?? "").toBe("");
        pane.setState("turnPhase", { kind: "Idle" });
        await wait();
        expect(getComposerDraft(BLOCK)).toBe("held");
        pane.dispose();
    });

    it("gives nothing back when a recovery sends the message itself", async () => {
        keep("sent by the recovery");
        const pane = mount();
        pane.signedInElsewhere();
        forgetRefusedSend(BLOCK);
        await wait();
        expect(getComposerDraft(BLOCK) ?? "").toBe("");
        pane.dispose();
    });
});
