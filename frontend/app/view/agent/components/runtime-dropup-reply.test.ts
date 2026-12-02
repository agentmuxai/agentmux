// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it } from "vitest";
import type { RuntimeAgreement } from "../process-runtime";
import { createReplyFacts } from "./runtime-dropup-reply";

const SONNET = "claude-sonnet-5-5";
const OPUS = "claude-opus-5-5";

/** The chip's reply facts over signals the test moves, as the pane's page state and srv's runtime event do. */
function harness() {
    const [lastReply, setLastReply] = createSignal<string | null>(null);
    const [observed, setObserved] = createSignal<string | null>(null);
    const [selected, setSelected] = createSignal("sonnet");
    const [agreement, setAgreement] = createSignal<RuntimeAgreement>({ kind: "agrees" });
    const facts = createReplyFacts(
        { get lastReplyModel() { return lastReply(); } },
        { observedModel: observed, shownAgreement: agreement },
        () => ({ model: selected() }),
        () => undefined
    );
    return { facts, setLastReply, setObserved, setSelected, setAgreement };
}

describe("the chip's reply mismatch across a model switch in the middle of a turn", () => {
    it("shows no mismatch for an old process's late call, nor after the restart, until the new process replies", () => {
        createRoot((dispose) => {
            const h = harness();
            // A turn on Sonnet, and the picker still on Sonnet: the reply agrees.
            h.setLastReply(SONNET);
            h.setObserved(SONNET);
            expect(h.facts.replyMismatchId()).toBeNull();

            // The picker moves to Opus mid-turn: a restart is coming, so the old reply is expected to differ.
            h.setSelected("opus");
            h.setAgreement({ kind: "pending", drift: [{ axis: "model", wanted: "opus", running: "sonnet" }] });
            expect(h.facts.replyMismatchId()).toBeNull();

            // A later call of the old process still answers on Sonnet (the page reads it again as the last reply).
            h.setLastReply(SONNET);
            h.setObserved(SONNET);
            expect(h.facts.replyMismatchId()).toBeNull();

            // The new process starts on Opus and agrees with the picker. srv dropped the old process's reply at its
            // spawn, so nothing confirms the page's last reply: no mismatch before the new process answers.
            h.setAgreement({ kind: "agrees" });
            h.setObserved(null);
            expect(h.facts.replyMismatchId()).toBeNull();

            // Its first reply is on Opus: it agrees.
            h.setLastReply(OPUS);
            h.setObserved(OPUS);
            expect(h.facts.replyMismatchId()).toBeNull();
            dispose();
        });
    });

    it("still shows the mismatch when the process that agrees with the picker answers on another model", () => {
        createRoot((dispose) => {
            const h = harness();
            h.setSelected("opus");
            h.setLastReply(SONNET);
            h.setObserved(SONNET);
            expect(h.facts.replyMismatchId()).toBe(SONNET);
            dispose();
        });
    });
});
