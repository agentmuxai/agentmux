// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Computers you watch (watched-computers.tsx): the list, Forget at once with no confirm in between, and the list read
// again after it; a failure is said in words and the list stays.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RemoteComputerInfo } from "@/types/rpc/RemoteComputerInfo";
import { WatchedComputersList, type WatchedComputersApi } from "./watched-computers";

afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

const ATRIUM: RemoteComputerInfo = { id: "c1", hostname: "Atrium", address: "192.0.2.2:5000", paired_ms: Date.now() - 5 * 60_000 };
const STOCKROOM: RemoteComputerInfo = { id: "c2", hostname: "stockroom", address: "192.0.2.3:5000", paired_ms: Date.now() - 3 * 3600_000 };

function mount(computers: RemoteComputerInfo[], opts: { forgetError?: string } = {}) {
    const forgotten: string[] = [];
    let held = [...computers];
    const api: WatchedComputersApi = {
        list: async () => [...held],
        forget: async (id) => {
            if (opts.forgetError) throw new Error(opts.forgetError);
            forgotten.push(id);
            held = held.filter((c) => c.id !== id);
        },
    };
    const view = render(() => <WatchedComputersList id="devices.watched_computers" description="About" api={api} />);
    return { ...view, forgotten };
}

describe("WatchedComputersList", () => {
    it("lists each computer with its address and when it paired", async () => {
        const { container } = mount([ATRIUM, STOCKROOM]);
        await screen.findByText("Atrium");
        expect(container.textContent).toContain("192.0.2.2:5000");
        expect(container.textContent).toContain("5 min ago");
        expect(container.textContent).toContain("3 h ago");
    });

    it("says how to pair when there are none", async () => {
        const { container } = mount([]);
        await waitFor(() => expect(container.textContent).toContain("No computers paired to watch"));
    });

    it("forgets a computer on one click, and the list is read again without it", async () => {
        const { forgotten, container } = mount([ATRIUM, STOCKROOM]);
        fireEvent.click(await screen.findByRole("button", { name: "Forget Atrium" }));
        await waitFor(() => expect(forgotten).toEqual(["c1"]));
        await waitFor(() => expect(container.textContent).not.toContain("Atrium"));
        expect(container.textContent).toContain("stockroom");
    });

    it("reads the list again now and then, so a computer paired elsewhere appears, and a failed read goes when one works", async () => {
        vi.useFakeTimers();
        let held: RemoteComputerInfo[] = [];
        let failing = true;
        const api: WatchedComputersApi = {
            list: async () => {
                if (failing) throw new Error("srv is busy");
                return [...held];
            },
            forget: async () => {},
        };
        const { container } = render(() => <WatchedComputersList id="devices.watched_computers" description="About" api={api} />);
        await vi.advanceTimersByTimeAsync(0);
        expect(screen.getByRole("alert").textContent).toBe("The computers you watch could not be read: srv is busy");
        failing = false;
        held = [ATRIUM];
        await vi.advanceTimersByTimeAsync(5_000);
        expect(container.textContent).toContain("Atrium");
        expect(screen.queryByRole("alert")).toBeNull();
    });

    it("keeps a row, and the Forget button a keyboard user is on, when a read finds the same computers", async () => {
        vi.useFakeTimers();
        // Each read gives new objects, as an RPC answer does.
        const api: WatchedComputersApi = { list: async () => [{ ...ATRIUM }, { ...STOCKROOM }], forget: async () => {} };
        render(() => <WatchedComputersList id="devices.watched_computers" description="About" api={api} />);
        await vi.advanceTimersByTimeAsync(0);
        const forget = screen.getByRole("button", { name: "Forget Atrium" });
        forget.focus();
        await vi.advanceTimersByTimeAsync(5_000);
        expect(screen.getByRole("button", { name: "Forget Atrium" })).toBe(forget);
        expect(document.activeElement).toBe(forget);
    });

    it("says in words when a computer could not be forgotten, and keeps it listed", async () => {
        const { container } = mount([ATRIUM], { forgetError: "srv is not answering" });
        fireEvent.click(await screen.findByRole("button", { name: "Forget Atrium" }));
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toBe("Atrium could not be forgotten: srv is not answering");
        expect(container.textContent).toContain("192.0.2.2:5000");
    });
});
