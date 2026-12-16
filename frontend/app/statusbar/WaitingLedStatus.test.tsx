// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The waiting LED shows while a prompt waits and goes when the last is answered, from the same registry the waiting tone
// reads; a click goes to the oldest, and the next click to the next.

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const [blocks] = createSignal<Record<string, object | undefined>>({});
vi.mock("@/app/store/global", () => ({
    MOS: { getMuxObjectAtom: (oref: string) => () => blocks()[oref] ?? {} },
    getSettingsKeyAtom: () => () => undefined,
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/notification/attention-list", () => ({ attentionWho: (id: string) => ({ name: id === "b1" ? "Korp" : "Loap" }) }));
const went = vi.fn();
vi.mock("./summary-go", () => ({ goToSummaryRow: (click: unknown) => went(click) }));
vi.mock("./status-bar-fit", () => ({ refitStatusBar: () => {} }));

import { __resetWaitingForYou, endWaitingForYou, startWaitingForYou } from "@/app/notification/waiting-for-you";
import { WaitingLedStatus } from "./WaitingLedStatus";

beforeEach(() => {
    __resetWaitingForYou();
    went.mockClear();
});
afterEach(cleanup);

describe("WaitingLedStatus", () => {
    it("shows nothing while nothing waits", () => {
        render(() => <WaitingLedStatus />);
        expect(screen.queryByRole("button")).toBeNull();
    });

    it("shows while a prompt waits, with how many and who, and goes when the last is answered", () => {
        render(() => <WaitingLedStatus />);
        startWaitingForYou("b1", "question", "Which one?");
        const chip = screen.getByRole("button");
        expect(chip.getAttribute("data-tip")).toContain("1 prompt waits for you");
        expect(chip.getAttribute("data-tip")).toContain("Korp asks you a question");
        startWaitingForYou("b2", "permission", "Allow Bash?");
        expect(screen.getByRole("button").textContent).toBe("2");
        endWaitingForYou("b1", "question");
        expect(screen.getByRole("button").textContent).toBe("1");
        endWaitingForYou("b2", "permission");
        expect(screen.queryByRole("button")).toBeNull();
    });

    it("a click goes to the oldest wait, and the next click to the next", async () => {
        vi.useFakeTimers();
        try {
            render(() => <WaitingLedStatus />);
            startWaitingForYou("b1", "question", "Which one?");
            vi.advanceTimersByTime(5);
            startWaitingForYou("b2", "permission", "Allow Bash?");
            fireEvent.click(screen.getByRole("button"));
            await vi.runAllTimersAsync();
            expect(went).toHaveBeenLastCalledWith(expect.objectContaining({ to: "pane", item: expect.objectContaining({ blockId: "b1" }) }));
            fireEvent.click(screen.getByRole("button"));
            await vi.runAllTimersAsync();
            expect(went).toHaveBeenLastCalledWith(expect.objectContaining({ to: "pane", item: expect.objectContaining({ blockId: "b2" }) }));
        } finally {
            vi.useRealTimers();
        }
    });
});
