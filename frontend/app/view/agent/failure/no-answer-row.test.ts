// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// The stored "No answer yet" row is shown without ending the turn, and taken off when srv clears the key.

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import { isNoAnswerRow, NO_ANSWER_TITLE, watchNoAnswerRow } from "./no-answer-row";

const hub = vi.hoisted(() => ({ stored: (() => undefined) as () => unknown }));
vi.mock("@/app/store/global", () => ({ getBlockMetaKeyAtom: () => () => hub.stored() }));

const row = { code: "no_output", title: NO_ANSWER_TITLE, detail: "", retryable: true } as AgentFailure;
const other = { code: "no_output", title: "Killed", detail: "", retryable: true } as AgentFailure;

function mount(initial: AgentFailure | undefined, showing: AgentFailure | null) {
    const dispatchPane = vi.fn();
    return createRoot((dispose) => {
        const [stored, setStored] = createSignal<AgentFailure | undefined>(initial);
        const [shown, setShown] = createSignal<AgentFailure | null>(showing);
        hub.stored = stored;
        watchNoAnswerRow("b", { dispatchPane }, () => (shown() ? { data: shown()! } : null) as never);
        return { dispatchPane, setStored, setShown, dispose };
    });
}

describe("watchNoAnswerRow", () => {
    it("knows its own row by class and title", () => {
        expect(isNoAnswerRow(row)).toBe(true);
        expect(isNoAnswerRow(other)).toBe(false);
        expect(isNoAnswerRow(undefined)).toBe(false);
    });

    it("shows the row without ending the turn when srv stores it", async () => {
        const m = mount(undefined, null);
        m.setStored(row);
        await Promise.resolve();
        expect(m.dispatchPane).toHaveBeenCalledWith(expect.objectContaining({ type: "FailureObserved", failure: row, source: "live", endsTurn: false }));
        m.dispose();
    });

    it("takes the row off when srv clears the key, and only its own row", async () => {
        const m = mount(row, row);
        m.dispatchPane.mockClear();
        m.setStored(undefined);
        await Promise.resolve();
        expect(m.dispatchPane).toHaveBeenCalledWith({ type: "FailureCleared", reason: "retracted", onlyCode: "no_output" });
        m.dispose();

        const unrelated = mount(row, other);
        unrelated.dispatchPane.mockClear();
        unrelated.setStored(undefined);
        await Promise.resolve();
        expect(unrelated.dispatchPane).not.toHaveBeenCalled();
        unrelated.dispose();
    });
});
