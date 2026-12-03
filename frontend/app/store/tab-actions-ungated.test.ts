// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// ANALYSIS_WINDOW_TAB_SWITCH_SMOOTHNESS_2026_09_24.md §6.4: with
// `window:keepinactivetabslaidout`, switching to a tab that has already been
// shown skips the reveal gate (nothing is left to hide: measured on #3686);
// a tab's first reveal, and every switch with the setting off, stay gated.

import { beforeEach, describe, expect, it, vi } from "vitest";

let mockActiveTabId = "tab-a";
const mockWorkspace = { oid: "ws-1" } as any;

// Same exact-shape mock as tab-actions.test.ts: global.ts destructures all of
// these off window-identity at import time.
vi.mock("./window-identity", () => ({
    workspace: () => mockWorkspace,
    activeTabId: () => mockActiveTabId,
    windowId: () => "",
    setWindowId: () => {},
    clientId: () => "",
    setClientId: () => {},
    staticTabId: () => "",
    setStaticTabId: () => {},
    client: () => ({}) as any,
    muxWindow: () => ({}) as any,
    tabAtom: () => ({}) as any,
    uiContext: () => ({}) as any,
}));

vi.mock("./services", () => ({
    WorkspaceService: { SetActiveTab: async () => undefined, CreateTab: async () => "t" },
}));

let keepLaidOut = false;
vi.mock("@/app/workspace/window-tab-visibility", () => ({
    keepInactiveTabsLaidOut: () => keepLaidOut,
}));

const holdRevealGate = vi.fn();
const scheduleRevealLift = vi.fn();
const logUngatedReveal = vi.fn();
const shown = new Set<string>();
let gateUp = false;
let shellsAt: number | null = null;
const gateWaiters: Array<() => void> = [];
vi.mock("./tab-reveal", () => ({
    holdRevealGate: (id: string) => holdRevealGate(id),
    scheduleRevealLift: () => scheduleRevealLift(),
    logUngatedReveal: (id: string) => logUngatedReveal(id),
    tabWasShown: (id: string) => shown.has(id),
    whenGateLifted: (fn: () => void) => (gateUp ? gateWaiters.push(fn) : fn()),
    tabSwitching: () => gateUp,
    shellsHandedToFrameAt: () => shellsAt,
    exemptTabFromTurns: () => {},
}));

import { setActiveTab } from "./tab-actions";

describe("setActiveTab reveal gate", () => {
    beforeEach(() => {
        mockActiveTabId = "tab-a";
        gateUp = false;
        keepLaidOut = false;
        shown.clear();
        holdRevealGate.mockClear();
        scheduleRevealLift.mockClear();
        logUngatedReveal.mockClear();
    });

    it("gates every switch with the setting off, even to a tab already shown", async () => {
        shown.add("tab-b");
        await setActiveTab("tab-b");
        expect(holdRevealGate).toHaveBeenCalledWith("tab-b");
        expect(scheduleRevealLift).toHaveBeenCalled();
        expect(logUngatedReveal).not.toHaveBeenCalled();
    });

    it("does not gate a tab's first reveal with the setting on: it shows from the intent, shells first", async () => {
        keepLaidOut = true;
        await setActiveTab("tab-b");
        expect(holdRevealGate).not.toHaveBeenCalled();
        expect(scheduleRevealLift).not.toHaveBeenCalled();
        expect(logUngatedReveal).toHaveBeenCalledWith("tab-b");
    });

    it("skips the gate for a tab already shown and kept laid out, and logs the reveal", async () => {
        keepLaidOut = true;
        shown.add("tab-b");
        await setActiveTab("tab-b");
        expect(holdRevealGate).not.toHaveBeenCalled();
        expect(scheduleRevealLift).not.toHaveBeenCalled();
        expect(logUngatedReveal).toHaveBeenCalledWith("tab-b");
    });

    it("logs the swap line for a tab already shown, once the swap is painted", async () => {
        const frames: FrameRequestCallback[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        keepLaidOut = true;
        shown.add("tab-b");
        await setActiveTab("tab-b");
        const swapLines = () => info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[perf] tab-switch-swap"));
        expect(swapLines()).toEqual([]);
        for (let i = 0; i < 6 && frames.length > 0; i++) frames.splice(0).forEach((cb) => cb(0));
        expect(swapLines()).toHaveLength(1);
        expect(swapLines()[0]).toMatch(/^\[perf\] tab-switch-swap to=tab-b kind=warm swap=\d+ms longest-task=(n\/a|\d+ms) first-frame=\d+ms$/);
        info.mockRestore();
        vi.unstubAllGlobals();
    });

    it("marks the swap line of a switch that a newer one superseded", async () => {
        const frames: FrameRequestCallback[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        keepLaidOut = true;
        shown.add("tab-b");
        shown.add("tab-c");
        await setActiveTab("tab-b");
        await setActiveTab("tab-c");
        for (let i = 0; i < 8 && frames.length > 0; i++) frames.splice(0).forEach((cb) => cb(0));
        const lines = info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[perf] tab-switch-swap"));
        expect(lines.find((l) => l.includes("to=tab-b"))).toContain("superseded=true");
        expect(lines.find((l) => l.includes("to=tab-c"))).not.toContain("superseded");
        info.mockRestore();
        vi.unstubAllGlobals();
    });

    it("says so, once, when the backend never commits a cold tab, and does not wait for ever", async () => {
        const frames: FrameRequestCallback[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        let t = 0;
        const now = vi.spyOn(performance, "now").mockImplementation(() => (t += 1500));
        keepLaidOut = false; // the old hiding mode still gates the tab
        await setActiveTab("tab-b"); // the active tab stays tab-a
        let rounds = 0;
        while (frames.length > 0 && rounds++ < 40) frames.splice(0).forEach((cb) => cb(0));
        const lines = info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[perf] tab-switch-swap"));
        expect(lines).toHaveLength(1);
        expect(lines[0]).toContain("uncommitted=true");
        expect(frames).toHaveLength(0);
        now.mockRestore();
        info.mockRestore();
        vi.unstubAllGlobals();
    });

    it("waits for a gate the commit raised again before it logs a cold swap", async () => {
        const frames: FrameRequestCallback[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        const swapLines = () => info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[perf] tab-switch-swap"));
        const run = () => {
            for (let i = 0; i < 8 && frames.length > 0; i++) frames.splice(0).forEach((cb) => cb(0));
        };
        keepLaidOut = false; // the old hiding mode still gates the tab
        gateWaiters.length = 0;
        await setActiveTab("tab-b"); // the first lift: the swap check is queued for two frames on
        mockActiveTabId = "tab-b"; // the backend commits the tab
        gateUp = true; // and the commit's reveal lift raises the gate again
        run();
        expect(swapLines()).toEqual([]);
        expect(gateWaiters).toHaveLength(1);
        gateUp = false; // the second lift
        gateWaiters.splice(0).forEach((fn) => fn());
        run();
        expect(swapLines()).toHaveLength(1);
        expect(swapLines()[0]).toContain("kind=cold");
        expect(swapLines()[0]).not.toContain("uncommitted");
        info.mockRestore();
        vi.unstubAllGlobals();
    });

    it("logs the swap line as cold for a tab the reveal gates", async () => {
        const frames: FrameRequestCallback[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        keepLaidOut = false; // the old hiding mode still gates the tab
        await setActiveTab("tab-b");
        const swapLines = () => info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[perf] tab-switch-swap"));
        // A gate lifted before the backend committed the tab is not its reveal: no line yet.
        for (let i = 0; i < 6 && frames.length > 0; i++) frames.splice(0).forEach((cb) => cb(0));
        expect(swapLines()).toEqual([]);
        mockActiveTabId = "tab-b";
        for (let i = 0; i < 6 && frames.length > 0; i++) frames.splice(0).forEach((cb) => cb(0));
        const lines = swapLines();
        expect(lines).toHaveLength(1);
        expect(lines[0]).toContain("kind=cold");
        info.mockRestore();
        vi.unstubAllGlobals();
    });
    it("logs a cold tab's swap line as soon as it is painted from the intent, without waiting for the commit", async () => {
        const frames: FrameRequestCallback[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        keepLaidOut = true;
        await setActiveTab("tab-b"); // never shown, and the active tab stays tab-a
        for (let i = 0; i < 6 && frames.length > 0; i++) frames.splice(0).forEach((cb) => cb(0));
        const lines = info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[perf] tab-switch-swap"));
        expect(lines).toHaveLength(1);
        expect(lines[0]).toContain("kind=cold");
        expect(lines[0]).not.toContain("uncommitted");
        info.mockRestore();
        vi.unstubAllGlobals();
    });

    it("adds the shells field only when the pane shells of this switch were handed to the frame", async () => {
        const swapLine = async (at: number | null) => {
            const frames: FrameRequestCallback[] = [];
            vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
            const info = vi.spyOn(console, "info").mockImplementation(() => {});
            shellsAt = at;
            keepLaidOut = true;
            shown.add("tab-b");
            await setActiveTab("tab-b");
            for (let i = 0; i < 6 && frames.length > 0; i++) frames.splice(0).forEach((cb) => cb(0));
            const line = info.mock.calls.map((c) => String(c[0])).find((l) => l.startsWith("[perf] tab-switch-swap"));
            info.mockRestore();
            vi.unstubAllGlobals();
            shellsAt = null;
            return line ?? "";
        };
        expect(await swapLine(null)).not.toContain("shells=");
        expect(await swapLine(-50)).not.toContain("shells=");
        expect(await swapLine(1e9)).toMatch(/ shells=\d+ms$/);
    });
});
