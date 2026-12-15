// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The dreams item of the status bar: nothing while nothing runs and nothing counts down; the running dreams and the
// countdown with its time left otherwise; a click opens the Dreams list while one runs, else My Agents.

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DreamsPulse } from "./dreams-pulse";

const h = vi.hoisted(() => ({
    state: null as null | ReturnType<typeof import("solid-js").createSignal<DreamsPulse>>,
    started: vi.fn(),
    openMemory: vi.fn(),
    openView: vi.fn(),
}));
vi.mock("./dreams-pulse", async (orig) => ({
    ...(await orig<typeof import("./dreams-pulse")>()),
    dreamsPulse: () => h.state![0](),
    startDreamsPulse: () => h.started(),
}));
vi.mock("@/app/store/section-panes", () => ({ openMemory: (...a: unknown[]) => h.openMemory(...a) }));
vi.mock("@/app/store/palette-open-pane", () => ({ openPane: (...a: unknown[]) => h.openView(...a) }));
vi.mock("@/app/view/agent/agent-picker-blockdef", () => ({ agentPickerBlockDef: () => ({ meta: { view: "agent" } }) }));

import { DreamsStatus } from "./DreamsStatus";

const HOUR = 3_600_000;
const pulse = (running: number, retiring: number, endsInHours: number | null): DreamsPulse => ({
    running,
    retiring,
    endsAtMs: endsInHours == null ? null : Date.now() + endsInHours * HOUR - 1000,
});

beforeEach(() => {
    h.openMemory.mockReset();
    h.openView.mockReset();
    h.openMemory.mockResolvedValue(undefined);
    h.openView.mockResolvedValue(undefined);
    h.state = createSignal<DreamsPulse>(pulse(0, 0, null));
});
afterEach(cleanup);

describe("DreamsStatus", () => {
    it("shows nothing while nothing runs and nothing counts down, and follows the pulse", () => {
        const { container } = render(() => <DreamsStatus />);
        expect(container.querySelector(".status-dreams")).toBeNull();
        expect(h.started).toHaveBeenCalled();
        h.state![1](pulse(2, 0, null));
        expect(screen.getByTestId("status-dreams-running").textContent).toBe("Dreaming 2");
    });

    it("says how many agents are retiring and how long is left on the first, and the total for a narrow bar", () => {
        h.state![1](pulse(2, 1, 20));
        render(() => <DreamsStatus />);
        expect(screen.getByTestId("status-dreams-running").textContent).toBe("Dreaming 2");
        expect(screen.getByTestId("status-dreams-retiring").textContent).toBe("1 retiring · 20 h");
        expect(document.querySelector(".status-dreams-total")?.textContent).toBe("3");
    });

    it("reads the clock when it draws, so a countdown that starts in a window open for a while shows its whole hours", () => {
        vi.useFakeTimers({ toFake: ["Date"] });
        try {
            render(() => <DreamsStatus />);
            vi.setSystemTime(Date.now() + 10 * 60_000);
            h.state![1](pulse(0, 1, 24));
            expect(screen.getByTestId("status-dreams-retiring").textContent).toBe("1 retiring · 24 h");
        } finally {
            vi.useRealTimers();
        }
    });

    it("draws only the part that applies", () => {
        h.state![1](pulse(0, 3, 0.5));
        render(() => <DreamsStatus />);
        expect(screen.queryByTestId("status-dreams-running")).toBeNull();
        expect(screen.getByTestId("status-dreams-retiring").textContent).toBe("3 retiring · 30 min");
    });

    it("opens the Dreams list while a dream runs", async () => {
        h.state![1](pulse(1, 1, 5));
        render(() => <DreamsStatus />);
        fireEvent.click(screen.getByTestId("status-dreams"));
        await vi.waitFor(() => expect(h.openMemory).toHaveBeenCalledWith("dreams"));
        expect(h.openView).not.toHaveBeenCalled();
    });

    it("opens My Agents, where the countdown has its Keep, when only a retirement counts down", async () => {
        h.state![1](pulse(0, 1, 5));
        render(() => <DreamsStatus />);
        fireEvent.click(screen.getByTestId("status-dreams"));
        await vi.waitFor(() => expect(h.openView).toHaveBeenCalledWith({ meta: { view: "agent" } }));
        expect(h.openMemory).not.toHaveBeenCalled();
    });

    it("names both in its tip", () => {
        h.state![1](pulse(1, 2, 7));
        render(() => <DreamsStatus />);
        const tip = screen.getByTestId("status-dreams").getAttribute("data-tip") ?? "";
        expect(tip).toContain("Dreams running now: 1");
        expect(tip).toContain("counting down to retirement: 2");
        expect(tip).toContain("7 h");
    });
});
