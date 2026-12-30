// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { createRoot, createSignal } from "solid-js";
import { expect, it, vi } from "vitest";
import { useRunningTurnReport } from "./useRunningTurnReport";

it("reports a turn as running only while srv's ledger and its status both say so", () => {
    const [state, setState] = createSignal<unknown>({
        turnLedger: { active: true, startedAtMs: 5_000 },
        turnPhase: { kind: "Idle" },
    });
    const dispatchDoc = vi.fn();
    const paneModel = {
        dispatchDoc,
        get state() {
            return state();
        },
    } as unknown as AgentPaneModel;
    const dispose = createRoot((d) => {
        useRunningTurnReport(paneModel);
        return d;
    });
    const last = () => dispatchDoc.mock.lastCall?.[0];
    // A ledger kept from before the pane was closed: the turn it speaks of has ended.
    expect(last()).toEqual({ type: "TurnReported", since: null });
    setState({ turnLedger: { active: true, startedAtMs: 5_000 }, turnPhase: { kind: "Streaming" } });
    expect(last()).toEqual({ type: "TurnReported", since: 5_000 });
    // A later pass of the same turn: a call the ended pass left without a result can't finish any more.
    setState({ turnLedger: { active: true, startedAtMs: 5_000, lastPassEndedAtMs: 7_000 }, turnPhase: { kind: "Streaming" } });
    expect(last()).toEqual({ type: "TurnReported", since: 7_000 });
    setState({ turnLedger: { active: false, startedAtMs: 5_000 }, turnPhase: { kind: "Streaming" } });
    expect(last()).toEqual({ type: "TurnReported", since: null });
    dispose();
});
