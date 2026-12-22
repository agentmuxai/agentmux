// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "<n> viewing" in the status bar: hidden while nobody watches, the count of devices, "driving" while one sent in the
// last two minutes, and a panel with each device, its agents and Stop viewing.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createRoot, createSignal, type JSX } from "solid-js";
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
    AnchoredPopover: (p: {
        class?: string;
        role?: JSX.HTMLAttributes<HTMLDivElement>["role"];
        children?: JSX.Element;
    }) => (
        <div class={p.class} role={p.role}>
            {p.children}
        </div>
    ),
}));

import { ViewingStatus } from "./ViewingStatus";
import { startViewingNotices } from "./viewing-notices";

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
        watching([
            row("c1", "Studio Mac", "computer", "loap"),
            row("c1", "Studio Mac", "computer", "korp"),
            row("p1", "Pixel 9", "phone", "loap"),
        ]);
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
        expect(
            [...panel.querySelectorAll(".viewing-driving")].map((e) => e.closest(".viewing-agent")?.textContent)
        ).toEqual(["loapdriving"]);
        expect(panel.textContent).toContain("it stays paired");
        fireEvent.click(screen.getByLabelText("Stop Studio Mac viewing"));
        await waitFor(() => expect(h.stop).toHaveBeenCalledWith({ device_id: "c1", resume: false }));
    });

    it("names a browser paired through AgentMux Away a Browser, and Stop viewing stops it by its own id", async () => {
        watching([row("away:abc", "Browser (AgentMux Away)", "away", "loap")]);
        render(() => <ViewingStatus />);
        fireEvent.click(screen.getByRole("button"));
        const panel = screen.getByRole("dialog");
        expect(panel.textContent).toContain("Browser (AgentMux Away)");
        expect(panel.querySelector(".viewing-kind")?.textContent).toBe("Browser");
        fireEvent.click(screen.getByLabelText("Stop Browser (AgentMux Away) viewing"));
        await waitFor(() => expect(h.stop).toHaveBeenCalledWith({ device_id: "away:abc", resume: false }));
    });

    it("tells the window of a new viewer with no status bar shown, and the bar coming and going changes nothing", () => {
        h.notify.mockReset();
        watching([row("c1", "Studio Mac", "computer", "loap")]);
        const dispose = createRoot((d) => (startViewingNotices(), d));
        expect(h.notify).not.toHaveBeenCalled();
        watching([row("c1", "Studio Mac", "computer", "loap"), row("p1", "Pixel 9", "phone", "korp")]);
        expect(h.notify).toHaveBeenCalledTimes(1);
        expect(h.notify.mock.calls[0][0].title).toBe("Pixel 9 is watching agents here");

        const bar = render(() => <ViewingStatus />);
        bar.unmount();
        render(() => <ViewingStatus />);
        watching([row("c1", "Studio Mac", "computer", "loap"), row("p1", "Pixel 9", "phone", "korp", NOW)]);
        expect(h.notify).toHaveBeenCalledTimes(2);
        expect(h.notify.mock.calls[1][0].title).toBe("Pixel 9 is driving an agent here");
        dispose();
    });

    it("links the note to Settings › Paired devices, and closes the panel with the chip so it doesn't reopen by itself", () => {
        watching([row("c1", "Studio Mac", "computer", "loap")]);
        render(() => <ViewingStatus />);
        fireEvent.click(screen.getByRole("button"));
        expect(screen.getByRole("dialog").querySelector(".viewing-note")?.textContent).toContain("Settings › Paired devices");
        watching([]);
        watching([row("p1", "Pixel 9", "phone", "korp")]);
        expect(screen.queryByRole("dialog")).toBeNull();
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
