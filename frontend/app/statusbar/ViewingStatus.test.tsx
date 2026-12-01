// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "<n> viewing" in the status bar: hidden while nobody watches, the count of devices, "driving" while one sent in the
// last two minutes, and a panel with each device, its agents and Stop viewing.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal, type JSX } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const [data, setData] = createSignal<any>(null);
const h = vi.hoisted(() => ({ opts: null as any, stop: vi.fn(), notify: vi.fn() }));

vi.mock("@/app/store/domain-store", () => ({
    createDomainStore: (opts: any) => {
        h.opts = opts;
        return { data: () => data(), follow: () => {} };
    },
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ViewerWatchingCommand: async () => ({ watching: [], now_ms: 5 }),
        ViewerStopWatchingCommand: (_c: unknown, req: unknown) => h.stop(req),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ pushNotification: (n: unknown) => h.notify(n) }));
vi.mock("@/app/element/anchored-popover", () => ({
    AnchoredPopover: (p: { class?: string; role?: JSX.HTMLAttributes<HTMLDivElement>["role"]; children?: JSX.Element }) => (
        <div class={p.class} role={p.role}>
            {p.children}
        </div>
    ),
}));

import { ViewingStatus } from "./ViewingStatus";

const NOW = 1_800_000_000_000;
const watching = (rows: any[]) => setData({ watching: rows, now_ms: NOW, local_ms: Date.now() });
const row = (device_id: string, device_name: string, device_kind: string, agent: string, last_sent_ms?: number) => ({
    device_id,
    device_name,
    device_kind,
    agent,
    since_ms: NOW - 60_000,
    ...(last_sent_ms === undefined ? {} : { last_sent_ms }),
});

beforeEach(() => {
    setData(null);
    h.stop.mockReset();
    h.stop.mockResolvedValue({});
});
afterEach(cleanup);

describe("ViewingStatus", () => {
    it("follows the watching list, reloaded when a feed opens or closes and when a device changes", async () => {
        render(() => <ViewingStatus />);
        expect(h.opts.events).toEqual(["ViewerWatchingChanged", "ViewerDevicesChanged"]);
        const loaded = await h.opts.load();
        expect(loaded.watching).toEqual([]);
        expect(typeof loaded.local_ms).toBe("number");
    });

    it("shows nothing while nobody watches", () => {
        watching([]);
        render(() => <ViewingStatus />);
        expect(screen.queryByRole("button")).toBeNull();
    });

    it("counts devices, not feeds, and says driving while one sent in the last two minutes", () => {
        watching([row("c1", "Studio Mac", "computer", "loap"), row("c1", "Studio Mac", "computer", "korp"), row("p1", "Pixel 9", "phone", "loap")]);
        render(() => <ViewingStatus />);
        expect(screen.getByRole("button").textContent).toBe("2 viewing");
        watching([row("c1", "Studio Mac", "computer", "loap", NOW - 1000)]);
        expect(screen.getByRole("button").textContent).toBe("1 viewing · driving");
        expect(screen.getByRole("button").classList.contains("status-viewing--driving")).toBe(true);
    });

    it("opens a panel with each device, its agents, which it drives, and Stop viewing, which keeps the pairing", async () => {
        watching([row("c1", "Studio Mac", "computer", "loap", NOW - 1000), row("p1", "Pixel 9", "phone", "korp")]);
        render(() => <ViewingStatus />);
        fireEvent.click(screen.getByRole("button"));
        const panel = screen.getByRole("dialog");
        expect(panel.textContent).toContain("Studio Mac");
        expect(panel.textContent).toContain("Computer");
        expect(panel.textContent).toContain("Pixel 9");
        expect(panel.textContent).toContain("Phone");
        expect([...panel.querySelectorAll(".viewing-driving")].map((e) => e.closest(".viewing-agent")?.textContent)).toEqual([
            "loapdriving",
        ]);
        expect(panel.textContent).toContain("it stays paired");
        fireEvent.click(screen.getByLabelText("Stop Studio Mac viewing"));
        await waitFor(() => expect(h.stop).toHaveBeenCalledWith({ device_id: "c1", resume: false }));
    });

    it("tells this window when a device starts watching after it loaded, not about one already there", () => {
        h.notify.mockReset();
        watching([row("c1", "Studio Mac", "computer", "loap")]);
        render(() => <ViewingStatus />);
        expect(h.notify).not.toHaveBeenCalled();
        watching([row("c1", "Studio Mac", "computer", "loap"), row("p1", "Pixel 9", "phone", "korp")]);
        expect(h.notify).toHaveBeenCalledTimes(1);
        expect(h.notify.mock.calls[0][0].title).toBe("Pixel 9 is watching agents here");
    });

    it("says when Stop viewing failed", async () => {
        watching([row("c1", "Studio Mac", "computer", "loap")]);
        h.stop.mockRejectedValue(new Error("srv refused"));
        render(() => <ViewingStatus />);
        fireEvent.click(screen.getByRole("button"));
        fireEvent.click(screen.getByLabelText("Stop Studio Mac viewing"));
        await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Couldn't stop it: srv refused"));
    });
});
