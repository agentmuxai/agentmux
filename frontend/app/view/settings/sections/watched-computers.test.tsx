// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Computers you watch (watched-computers.tsx): the list, Forget at once with no confirm in between, and the list read
// again after it; a failure is said in words and the list stays.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import type { RemoteComputerInfo } from "@/types/rpc/RemoteComputerInfo";
import { WatchedComputersList, type WatchedComputersApi } from "./watched-computers";

afterEach(() => cleanup());

const AREA54: RemoteComputerInfo = { id: "c1", hostname: "Area54", address: "10.0.0.2:5000", paired_ms: Date.now() - 5 * 60_000 };
const STARPOWER: RemoteComputerInfo = { id: "c2", hostname: "starpower", address: "10.0.0.3:5000", paired_ms: Date.now() - 3 * 3600_000 };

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
        const { container } = mount([AREA54, STARPOWER]);
        await screen.findByText("Area54");
        expect(container.textContent).toContain("10.0.0.2:5000");
        expect(container.textContent).toContain("5 min ago");
        expect(container.textContent).toContain("3 h ago");
    });

    it("says how to pair when there are none", async () => {
        const { container } = mount([]);
        await waitFor(() => expect(container.textContent).toContain("No computers paired to watch"));
    });

    it("forgets a computer on one click, and the list is read again without it", async () => {
        const { forgotten, container } = mount([AREA54, STARPOWER]);
        fireEvent.click(await screen.findByRole("button", { name: "Forget Area54" }));
        await waitFor(() => expect(forgotten).toEqual(["c1"]));
        await waitFor(() => expect(container.textContent).not.toContain("Area54"));
        expect(container.textContent).toContain("starpower");
    });

    it("says in words when a computer could not be forgotten, and keeps it listed", async () => {
        const { container } = mount([AREA54], { forgetError: "srv is not answering" });
        fireEvent.click(await screen.findByRole("button", { name: "Forget Area54" }));
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toBe("Area54 could not be forgotten: srv is not answering");
        expect(container.textContent).toContain("10.0.0.2:5000");
    });
});
