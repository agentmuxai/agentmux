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
// What srv's runtime rows add to this window's registry: a pane that waits in another window or a floating pane.
const [rowItems, setRowItems] = createSignal<object[]>([]);
vi.mock("@/app/notification/attention-list", () => ({
    attentionWho: (id: string) => ({ name: id === "b1" ? "Korp" : "Loap" }),
    attentionItems: () => rowItems(),
}));
const went = vi.fn();
vi.mock("./summary-go", () => ({ goToSummaryRow: (click: unknown) => went(click) }));
vi.mock("./status-bar-fit", () => ({ refitStatusBar: () => {} }));

import { __resetWaitingForYou, applyUserAttention, endWaitingForYou, startWaitingForYou, type UserAttention } from "@/app/notification/waiting-for-you";
import { WaitingLedStatus } from "./WaitingLedStatus";

beforeEach(() => {
    setRowItems([]);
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

describe("WaitingLedStatus: a wait whose tone sounds in another window", () => {
    it("shows for a pane that srv's rows say waits in a floating pane, and a click reveals it there", async () => {
        render(() => <WaitingLedStatus />);
        setRowItems([{ blockId: "bf", name: "Korp", what: "needs you in a Browser pane", since: 1, kinds: ["browser"], local: false }]);
        const chip = screen.getByRole("button");
        expect(chip.getAttribute("data-tip")).toContain("Korp needs you in a Browser pane");
        fireEvent.click(chip);
        await Promise.resolve();
        expect(went).toHaveBeenLastCalledWith(expect.objectContaining({ to: "pane", item: expect.objectContaining({ blockId: "bf", local: false }) }));
    });

    it("shows for a wait srv announced for another window, and goes when srv says it ended", () => {
        render(() => <WaitingLedStatus />);
        const a = { key: "f1", block_id: "b2", kind: "consent", text: "SSH?", window_ids: ["floating-1"], since_ms: 0, active: true } as UserAttention;
        applyUserAttention(a, "main");
        expect(screen.getByRole("button").getAttribute("data-tip")).toContain("Loap asks for your consent");
        applyUserAttention({ ...a, active: false }, "main");
        expect(screen.queryByRole("button")).toBeNull();
    });

    it("counts this window's own wait and another window's once each, and a pane in both once", () => {
        render(() => <WaitingLedStatus />);
        startWaitingForYou("b1", "question", "Which one?");
        setRowItems([
            { blockId: "b1", name: "Korp", what: "asks you a question", since: 1, local: true },
            { blockId: "bf", name: "Klon", what: "needs you in a Browser pane", since: 2, local: false },
        ]);
        expect(screen.getByRole("button").textContent).toBe("2");
    });
});
