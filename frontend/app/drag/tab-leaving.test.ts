// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The windows here are channels in one page: each hears the others, as the windows of the app do. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ ask: vi.fn(), taken: vi.fn() }));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ askBeforeMoving: hub.ask, blocksOfTab: (tab: string) => [tab] }));
vi.mock("@/store/global", () => ({ getApi: () => ({ tabDropTaken: hub.taken }) }));
vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<Record<string, unknown>>()),
    isMacOS: () => true,
}));

import { takenByAnotherWindow } from "./tab-handover";
import { askForTab, letTabsLeave, mayTearOff } from "./tab-leaving";

const tick = () => new Promise((resolve) => setTimeout(resolve, 20));
const stop: Array<() => void> = [];
const page = (label: string, isLastTab = false) => stop.push(letTabsLeave(label, () => ({ isLastTab })));

/** The person's question: one for the tab, whoever asks, answered for all at once, as the Editor's is. */
let answer: (go: boolean) => void;

beforeEach(() => {
    let resolve = (_go: boolean) => {};
    const question = new Promise<boolean>((r) => (resolve = r));
    answer = resolve;
    hub.ask.mockReset().mockReturnValue(question);
    hub.taken.mockReset();
});
afterEach(() => {
    for (const s of stop.splice(0)) s();
});

describe("a tab another window asks for", () => {
    it("is asked about in its own window only, and says how it leaves", async () => {
        page("window-2", true);
        page("window-3");
        const asked = askForTab("t1", "window-2");
        answer(true);
        await expect(asked).resolves.toEqual({ isLastTab: true });
        expect(hub.ask.mock.calls).toEqual([[["t1"]]]);
    });

    it("stays when the person keeps the text, or the question fails", async () => {
        page("window-2");
        const asked = askForTab("t1", "window-2");
        answer(false);
        await expect(asked).resolves.toBeNull();
        hub.ask.mockRejectedValue(new Error("no pane"));
        await expect(askForTab("t1", "window-2")).resolves.toBeNull();
    });

    it("goes to the last window it was dropped on, when it was dropped again while the question was up", async () => {
        page("window-2");
        const other = vi.fn();
        // A window that asked before this one: only its ask is played here.
        const channel = new BroadcastChannel("agentmux:tab-leaving");
        channel.onmessage = ({ data }) => data.id === "earlier" && other(data.kind);
        channel.postMessage({ kind: "ask", id: "earlier", tabId: "t1", label: "window-2" });
        await tick();
        const asked = askForTab("t1", "window-2");
        await tick();
        answer(true);
        await expect(asked).resolves.toEqual({ isLastTab: false });
        await vi.waitFor(() => expect(other.mock.calls).toEqual([["stays"]]));
        channel.close();
    });

    it("goes one way only when it is dragged again while the question is up: the last one", async () => {
        page("window-2");
        const joined = askForTab("t1", "window-2");
        await tick();
        const tornOff = mayTearOff("t1");
        answer(true);
        await expect(tornOff).resolves.toBe(true);
        await expect(joined).resolves.toBeNull();
    });

    it("the same the other way round: torn off first, then dropped on a window", async () => {
        page("window-2");
        const tornOff = mayTearOff("t1");
        const joined = askForTab("t1", "window-2");
        await tick();
        answer(true);
        await expect(joined).resolves.toEqual({ isLastTab: false });
        await expect(tornOff).resolves.toBe(false);
    });

    it("still goes when its window hears of the drop after the other one asked", async () => {
        page("window-2");
        const asked = askForTab("t1", "window-2");
        await tick();
        hub.taken.mockResolvedValue(true);
        await takenByAnotherWindow("t1");
        answer(true);
        await expect(asked).resolves.toEqual({ isLastTab: false });
    });

    it("a window waits for the last tab dropped on it only", async () => {
        page("window-2");
        const first = askForTab("t1", "window-2");
        const second = askForTab("t2", "window-2");
        await expect(first).resolves.toBeNull();
        answer(true);
        await expect(second).resolves.toEqual({ isLastTab: false });
    });
});
