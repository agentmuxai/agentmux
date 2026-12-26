// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The row for a message that was not sent: its actions, and what it leaves out. */

import { describe, expect, it, vi } from "vitest";
import { failureToRow, type FailureActions, type FailureViewState } from "./failure-accessory";
import { refusedMessageFailure } from "./refused-message";

const view: FailureViewState = { expanded: false, autoRetryIn: null, retrying: false };
const actions = () => ({ openSettings: vi.fn(), dismiss: vi.fn(), retry: vi.fn(), toggleDetails: vi.fn() }) as unknown as FailureActions;
const labels = (error: string) => failureToRow(refusedMessageFailure(error), view, actions()).actions.map((a) => a.label ?? "close");

describe("the row for a message that was not sent", () => {
    const billing = "billing guardrails require owner confirmation; in Settings set x (the project is p-1)";

    it("opens Settings for a billing refusal, with no Retry and no internal words", () => {
        const on = actions();
        const row = failureToRow(refusedMessageFailure(billing), view, on);
        expect(labels(billing)).toEqual(["Open Settings", "close"]);
        row.actions[0].onClick?.(undefined as unknown as MouseEvent);
        expect(on.openSettings).toHaveBeenCalledOnce();
        expect(row.meta).toBe("");
        expect(`${row.title} ${row.detail}`).not.toMatch(/agy:|guardrails|unknown_non_zero/);
    });

    it("has only Dismiss when there is nothing to open", () => {
        expect(labels("no controller for block 1")).toEqual(["close"]);
    });

    it("offers Retry after a refused Retry, next to the way to the fix", () => {
        const on = actions();
        const row = failureToRow(refusedMessageFailure(billing, true), view, on);
        expect(row.actions.map((a) => a.label ?? "close")).toEqual(["Open Settings", "Retry", "close"]);
        row.actions[1].onClick?.(undefined as unknown as MouseEvent);
        expect(on.retry).toHaveBeenCalledOnce();
    });

    it("offers Details for an error it does not know", () => {
        expect(labels("something odd")).toEqual(["Details", "close"]);
    });
});
