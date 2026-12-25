// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ sinks: new Set<(blockId: string, event: unknown) => void>() }));

vi.mock("@/app/store/agent-pane-state-store", () => ({
    addEventListener: (sink: (blockId: string, event: unknown) => void) => {
        hub.sinks.add(sink);
        return () => hub.sinks.delete(sink);
    },
}));
vi.mock("../hooks/useAgentFailure", () => ({ COMPLETION_GRACE_MS: 4000 }));

import { useSignInDoneElsewhere } from "./useSignInDoneElsewhere";

const emit = (event: unknown, blockId = "block-1") => hub.sinks.forEach((sink) => sink(blockId, event));
const turnCompleted = { type: "turn-ended", outcome: "completed" };

function mount({ signedOutAtStart = true } = {}) {
    const [signedOut, setSignedOut] = createSignal(signedOutAtStart);
    const [signInPending, setPending] = createSignal(false);
    const paneModel = { state: { failure: null as null | { data: { code: string } } } };
    const onSignedIn = vi.fn();
    const dispose = createRoot((dispose) => {
        useSignInDoneElsewhere({ blockId: "block-1", paneModel: paneModel as any, signedOut, signInPending, onSignedIn });
        return dispose;
    });
    return { setSignedOut, setPending, paneModel, onSignedIn, dispose };
}

describe("useSignInDoneElsewhere", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => {
        vi.useRealTimers();
        hub.sinks.clear();
    });

    it("ends the pane's sign-in once a turn completes with no failure", () => {
        const m = mount();
        m.setPending(true);
        m.setSignedOut(false); // The turn that signed-in agent ran already says so.
        emit(turnCompleted);
        expect(m.onSignedIn).not.toHaveBeenCalled(); // A failure of that turn may still be on its way.
        vi.advanceTimersByTime(4000);
        expect(m.onSignedIn).toHaveBeenCalledOnce();
        m.dispose();
    });

    it("leaves it when the completed turn failed on the sign-in", () => {
        const m = mount();
        m.setPending(true);
        emit(turnCompleted);
        m.paneModel.state.failure = { data: { code: "auth" } };
        vi.advanceTimersByTime(4000);
        expect(m.onSignedIn).not.toHaveBeenCalled();
        m.dispose();
    });

    it("leaves a sign-in the person started while signed in", () => {
        const m = mount({ signedOutAtStart: false });
        m.setPending(true);
        emit(turnCompleted);
        vi.advanceTimersByTime(4000);
        expect(m.onSignedIn).not.toHaveBeenCalled();
        m.dispose();
    });

    it("leaves a sign-in started after a refused turn had ended", () => {
        const m = mount();
        emit(turnCompleted); // The refused turn.
        vi.advanceTimersByTime(500);
        m.setPending(true); // "Sign in again", which also takes the failure off the pane.
        vi.advanceTimersByTime(4000);
        expect(m.onSignedIn).not.toHaveBeenCalled();
        m.dispose();
    });

    it("leaves a sign-in cancelled and started again since the turn ended", () => {
        const m = mount();
        m.setPending(true);
        emit(turnCompleted);
        m.setPending(false);
        m.setPending(true);
        vi.advanceTimersByTime(4000);
        expect(m.onSignedIn).not.toHaveBeenCalled();
        m.dispose();
    });

    it("does nothing with no sign-in pending, for another pane, or for a turn that did not complete", () => {
        const m = mount();
        emit(turnCompleted);
        vi.advanceTimersByTime(4000);
        m.setPending(true);
        emit(turnCompleted, "block-2");
        emit({ type: "turn-ended", outcome: "interrupted" });
        vi.advanceTimersByTime(4000);
        expect(m.onSignedIn).not.toHaveBeenCalled();
        m.dispose();
    });
});
