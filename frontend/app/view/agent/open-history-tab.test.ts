// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Regression test for the concurrent-open race flagged independently by
 * both reagent (P2) and codex (P2) on PR #2539: two near-simultaneous
 * `openOrFocusHistoryTab` calls (a double-click, or the link row and the
 * context menu entry both firing before the first `pane.open` RPC
 * resolves) must not each push a duplicate history tab.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// vi.mock calls below are hoisted by vitest above this import, so the
// module under test picks up the mocked dependencies despite the normal
// (not dynamic) import order here — avoids a top-level `await import()`,
// which `tsc --noEmit` rejects under this repo's module/target config even
// though vitest's own esbuild transform handles it fine at test time.
import { KEPT_AT_MOST_MS, keysBlockOf, tabKeptInFront } from "@/app/store/tab-kept-in-front";
import { noteHistoryLanded } from "./history/history-landing";
import { registerJumpArrow } from "./jump-place";
import { registerMessageJumpControls, type MessageJumpControls } from "./message-jump-bridge";
import { conversationIsBeside, openOrFocusHistoryTab, returnToConversation } from "./open-history-tab";

const getNodeByBlockId = vi.fn();
const openBlockInStack = vi.fn();
const setActiveBlockInStack = vi.fn();
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({ getNodeByBlockId }),
    openBlockInStack: (...args: unknown[]) => openBlockInStack(...args),
    setActiveBlockInStack: (...args: unknown[]) => setActiveBlockInStack(...args),
}));

const revealBlock = vi.hoisted(() => vi.fn(async () => ({ ok: true })));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock }));

const getObjectValue = vi.fn();
const pushNotification = vi.fn();
vi.mock("@/app/store/global", () => ({
    pushNotification: (...args: unknown[]) => pushNotification(...args),
    MOS: {
        getObjectValue: (...args: unknown[]) => getObjectValue(...args),
        makeORef: (kind: string, id: string) => `${kind}:${id}`,
    },
}));

vi.mock("./providers", () => ({
    getProvider: (id: string) => (id === "claude" ? { styledOutputFormat: "claude-stream-json" } : undefined),
}));

const setBlockMeta = vi.fn();
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: (...args: unknown[]) => setBlockMeta(...args) }));

const holdLeafRevealGate = vi.fn();
const scheduleLeafRevealLift = vi.fn();
vi.mock("@/app/store/tab-reveal", () => ({
    holdLeafRevealGate: (...args: unknown[]) => holdLeafRevealGate(...args),
    scheduleLeafRevealLift: (...args: unknown[]) => scheduleLeafRevealLift(...args),
}));

describe("openOrFocusHistoryTab concurrency (reagent P2 / codex P2 on PR #2539)", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block"] } });
        getObjectValue.mockReturnValue(undefined); // no existing history tab in the stack
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("two concurrent calls for the same pane/agent open only ONE tab", async () => {
        let resolveRpc: (v: unknown) => void;
        openBlockInStack.mockReturnValue(
            new Promise((resolve) => {
                resolveRpc = resolve;
            })
        );

        const first = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });
        const second = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });

        // Both calls are in flight, neither has resolved yet — the RPC must
        // have been issued exactly once (the actual bug: it used to fire
        // twice here).
        expect(openBlockInStack).toHaveBeenCalledTimes(1);

        resolveRpc!("history-block-1");
        await Promise.all([first, second]);

        expect(openBlockInStack).toHaveBeenCalledTimes(1);
    });

    it("the newest position asked for while the tab is being opened goes to that tab, before the app has loaded it", async () => {
        let opened: (id: string) => void = () => {};
        openBlockInStack.mockReturnValue(new Promise((resolve) => (opened = resolve)));
        const at = (n: number) => ({ at_byte: n * 100, n });
        const calls = [1, 2, 3].map((n) => openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(n) }));

        // In the pane's stack already, and its block still unknown (`getObjectValue` answers nothing).
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block", "history-block-1"] } });
        opened("history-block-1");
        await Promise.all(calls);

        expect(openBlockInStack).toHaveBeenCalledTimes(1);
        expect(openBlockInStack.mock.calls[0][3]).toMatchObject({ "agent:historyAt": at(1) });
        expect(setBlockMeta.mock.calls).toEqual([["history-block-1", { "agent:historyAt": at(3) }]]);
    });

    it("a position asked for while an open tab is being shown goes to it too", async () => {
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block", "history-block-1"] } });
        getObjectValue.mockImplementation((ref: string) => (ref === "block:history-block-1" ? { meta: { "agent:historyTabFor": "agent-1" } } : undefined));
        let written: () => void = () => {};
        setBlockMeta.mockReturnValueOnce(new Promise<void>((resolve) => (written = resolve)));
        const calls = [1, 2].map((n) => openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: { at_byte: n, n } }));
        written();
        await Promise.all(calls);
        expect(openBlockInStack).not.toHaveBeenCalled();
        expect(setBlockMeta.mock.calls.map((c) => c[1]["agent:historyAt"].n)).toEqual([1, 2]);
    });

    it("opens the history block as a tab of the live block's own pane, with the history meta", async () => {
        getObjectValue.mockReturnValue({ meta: { agentId: "agent-1", agentOutputFormat: "claude-stream-json", agentName: "Ann" } });
        openBlockInStack.mockResolvedValue("history-block-1");
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });
        expect(openBlockInStack).toHaveBeenCalledWith(expect.anything(), { blockId: "live-block" }, "agent", {
            view: "agent",
            agentId: "agent-1",
            "agent:historyTabFor": "agent-1",
            "agent:historySourceBlockId": "live-block",
            agentOutputFormat: "claude-stream-json",
            agentName: "Ann",
        });
    });

    it("from a pane that isn't the agent's own (Drone, the picker), the tab reads through itself", async () => {
        getObjectValue.mockReturnValue({ meta: { view: "drone" } });
        openBlockInStack.mockResolvedValue("history-block-1");
        await openOrFocusHistoryTab({ currentBlockId: "drone-block", agentId: "agent-1", provider: "claude", agentName: "Ann" });
        expect(openBlockInStack).toHaveBeenCalledWith(expect.anything(), { blockId: "drone-block" }, "agent", {
            view: "agent",
            agentId: "agent-1",
            "agent:historyTabFor": "agent-1",
            agentOutputFormat: "claude-stream-json",
            agentName: "Ann",
        });
    });

    it("an agent on a harness AgentMux no longer offers still reads its history with the translator it was written for", async () => {
        getObjectValue.mockReturnValue({ meta: { view: "drone" } });
        openBlockInStack.mockResolvedValue("history-block-1");
        await openOrFocusHistoryTab({ currentBlockId: "drone-block", agentId: "agent-1", provider: "antigravity", agentName: "Ann" });
        expect(openBlockInStack).toHaveBeenCalledWith(
            expect.anything(),
            { blockId: "drone-block" },
            "agent",
            expect.objectContaining({ agentOutputFormat: "agy-stream-json" })
        );
    });

    it("a requested position goes on a new tab's meta, and on an existing tab's meta when it is only focused", async () => {
        const at = { at_ms: 5, at_byte: 99, n: 1 };
        openBlockInStack.mockResolvedValue("history-block-1");
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at });
        expect(openBlockInStack).toHaveBeenCalledWith(
            expect.anything(),
            { blockId: "live-block" },
            "agent",
            expect.objectContaining({ "agent:historyAt": at })
        );

        getObjectValue.mockImplementation((oref: string) =>
            oref === "block:history-block-1" ? { meta: { "agent:historyTabFor": "agent-1" } } : undefined
        );
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block", "history-block-1"] } });
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at });
        expect(setBlockMeta).toHaveBeenCalledWith("history-block-1", { "agent:historyAt": at });
    });

    it("notifies instead of throwing when the tab cannot be opened", async () => {
        openBlockInStack.mockRejectedValue(new Error("boom"));
        await expect(
            openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" })
        ).resolves.toBeUndefined();
        expect(pushNotification).toHaveBeenCalledWith(
            expect.objectContaining({ type: "error", title: "Agent History failed to open", message: "boom" })
        );
    });

    it("a call AFTER the first fully resolves is independent — re-opening (already-open case) still works", async () => {
        openBlockInStack.mockResolvedValue("history-block-1");
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });
        expect(openBlockInStack).toHaveBeenCalledTimes(1);

        // Now the tab exists — a later, non-overlapping call must focus it,
        // not open a second one.
        getObjectValue.mockImplementation((oref: string) =>
            oref === "block:history-block-1" ? { meta: { "agent:historyTabFor": "agent-1" } } : undefined,
        );
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block", "history-block-1"] } });

        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });
        expect(openBlockInStack).toHaveBeenCalledTimes(1); // still just the one from before
        expect(setActiveBlockInStack).toHaveBeenCalledWith(expect.anything(), "node-1", "history-block-1");
    });

    it("concurrent calls for DIFFERENT agents/panes are independent — each gets its own RPC", async () => {
        openBlockInStack.mockResolvedValue("history-block-x");

        await Promise.all([
            openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" }),
            openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-2" }),
        ]);

        expect(openBlockInStack).toHaveBeenCalledTimes(2);
    });
});

// SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22: both the "already open,
// just switch" and "not open yet, create it" paths force the same
// pushBlockOntoStack/setActiveBlockInStack remount, so both must be gated.
describe("openOrFocusHistoryTab reveal gate (SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22)", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block"] } });
        getObjectValue.mockReturnValue(undefined);
        holdLeafRevealGate.mockReturnValue(1);
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("holds the gate on the pane's own node id for the create-new-tab path, and schedules the lift with the SAME generation token", async () => {
        holdLeafRevealGate.mockReturnValue(7);
        openBlockInStack.mockResolvedValue("history-block-1");
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });
        expect(holdLeafRevealGate).toHaveBeenCalledWith("node-1");
        // Codex's review of PR #2761: the returned generation token must be
        // threaded through unchanged so tab-reveal.ts can detect staleness.
        expect(scheduleLeafRevealLift).toHaveBeenCalledWith("node-1", 7);
    });

    it("holds and schedules the lift for the already-open switch-to-existing path too", async () => {
        getObjectValue.mockImplementation((oref: string) =>
            oref === "block:history-block-1" ? { meta: { "agent:historyTabFor": "agent-1" } } : undefined,
        );
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block", "history-block-1"] } });
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });
        expect(holdLeafRevealGate).toHaveBeenCalledWith("node-1");
        expect(scheduleLeafRevealLift).toHaveBeenCalledWith("node-1", 1);
        expect(openBlockInStack).not.toHaveBeenCalled();
    });

    it("schedules the lift even when the pane.open RPC rejects", async () => {
        openBlockInStack.mockRejectedValue(new Error("boom"));
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });
        expect(scheduleLeafRevealLift).toHaveBeenCalledWith("node-1", 1);
    });

    it("does not hold the gate at all when the pane's own node can't be found", async () => {
        getNodeByBlockId.mockReturnValue(undefined);
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1" });
        expect(holdLeafRevealGate).not.toHaveBeenCalled();
    });
});

describe("returnToConversation", () => {
    beforeEach(() => vi.clearAllMocks());

    it("shows the conversation's tab again, and its pane when History has been moved to another", () => {
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block", "history-block"] } });
        expect(conversationIsBeside("history-block", "live-block")).toBe(true);
        returnToConversation("history-block", "live-block");
        expect(setActiveBlockInStack).toHaveBeenCalledWith(expect.anything(), "node-1", "live-block");
        // Both tabs are laid out: a cover over the pane would only be seen as a blank.
        expect(holdLeafRevealGate).not.toHaveBeenCalled();

        setActiveBlockInStack.mockClear();
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["history-block"] } });
        expect(conversationIsBeside("history-block", "live-block")).toBe(false);
        expect(revealBlock).not.toHaveBeenCalled();
        returnToConversation("history-block", "live-block");
        expect(setActiveBlockInStack).not.toHaveBeenCalled();
        // Whatever tab or window that pane is in.
        expect(revealBlock).toHaveBeenCalledWith("live-block", { source: "history" });
    });
});

describe("Up from the conversation into History", () => {
    /** The pane's own data: the test says which tab is active, as the layout does. */
    let pane: { blockStack: string[]; activeBlockId: string };
    /** What the server takes to add the tab. */
    let opening: Promise<void> | undefined;
    /** History's own jump, there from the start unless a test says otherwise. */
    const previous = vi.fn();
    let forget = () => {};
    const historyIsUp = () => (forget = registerMessageJumpControls("history-block-1", { previous } as unknown as MessageJumpControls));
    const at = (n: number) => ({ prompt: "before" as const, at_line: 5, n });
    beforeEach(() => {
        vi.clearAllMocks();
        vi.useFakeTimers();
        opening = undefined;
        historyIsUp();
        pane = { blockStack: ["live-block", "third-block"], activeBlockId: "live-block" };
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: pane });
        getObjectValue.mockReturnValue(undefined);
        // As the layout does: the tab joins the pane, and comes to the front unless the caller says no then.
        openBlockInStack.mockImplementation(async (_model, _target, _view, _meta, show?: (id: string) => boolean) => {
            await opening;
            pane.blockStack = [...pane.blockStack, "history-block-1"];
            if (!show || show("history-block-1")) pane.activeBlockId = "history-block-1";
            return "history-block-1";
        });
    });
    afterEach(async () => {
        // Whatever a test left opening ends here: the next Up of the same pane waits for it.
        historyIsUp();
        await vi.advanceTimersByTimeAsync(2 * KEPT_AT_MOST_MS);
        vi.useRealTimers();
        forget();
    });

    it("keeps the conversation drawn until History stands on the message, with no cover over the pane", async () => {
        const done = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(1) });
        await vi.advanceTimersByTimeAsync(500);
        expect(openBlockInStack).toHaveBeenCalledTimes(1);
        expect(tabKeptInFront("node-1", "history-block-1")).toBe("live-block");
        noteHistoryLanded(1);
        await vi.advanceTimersByTimeAsync(200);
        await done;
        expect(tabKeptInFront("node-1", "history-block-1")).toBeUndefined();
        expect(holdLeafRevealGate).not.toHaveBeenCalled();
        expect(setActiveBlockInStack).not.toHaveBeenCalled();
    });

    it("leaves the keys to the conversation while History is up and has not landed yet: landing would undo a press", async () => {
        let pressed = 0;
        const done = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(24), further: () => pressed });
        await vi.advanceTimersByTimeAsync(500);
        expect(pane.activeBlockId).toBe("history-block-1");
        expect(keysBlockOf("history-block-1")).toBe("live-block");
        pressed = 2;
        expect(previous).not.toHaveBeenCalled();
        noteHistoryLanded(24);
        await vi.advanceTimersByTimeAsync(200);
        await done;
        expect(previous).toHaveBeenCalledTimes(2);
        expect(keysBlockOf("history-block-1")).toBe("history-block-1");
    });

    it("waits until the message stands in its place, when a long record's rows are still being measured", async () => {
        const pane = document.createElement("div");
        pane.className = "agent-view";
        pane.innerHTML = `<div class="agent-document"><div data-node-id="m" class="agent-jump-target"></div></div><button></button>`;
        const forget = registerJumpArrow("history-block-1", pane.querySelector("button")!);
        let top = -3900;
        pane.querySelector(".agent-document")!.getBoundingClientRect = () => ({ top: 0, bottom: 500 }) as DOMRect;
        pane.querySelector(".agent-jump-target")!.getBoundingClientRect = () => ({ top }) as DOMRect;
        void openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(6) });
        await vi.advanceTimersByTimeAsync(10);
        noteHistoryLanded(6);
        await vi.advanceTimersByTimeAsync(700);
        expect(tabKeptInFront("node-1", "history-block-1")).toBe("live-block");
        top = 0;
        await vi.advanceTimersByTimeAsync(200);
        expect(tabKeptInFront("node-1", "history-block-1")).toBeUndefined();
        forget();
    });

    it("opens from a pane that has only the conversation", async () => {
        const only: { blockId: string; blockStack?: string[]; activeBlockId?: string } = { blockId: "live-block" };
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: only });
        openBlockInStack.mockImplementation(async (_model, _target, _view, _meta, show: (id: string) => boolean) => {
            only.blockStack = ["live-block", "history-block-1"];
            only.activeBlockId = "live-block";
            if (show("history-block-1")) only.activeBlockId = "history-block-1";
            return "history-block-1";
        });
        void openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(12) });
        await vi.advanceTimersByTimeAsync(50);
        expect([only.activeBlockId, tabKeptInFront("node-1", "history-block-1")]).toEqual(["history-block-1", "live-block"]);
    });

    it("another request's landing does not show it", async () => {
        void openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(2) });
        await vi.advanceTimersByTimeAsync(100);
        noteHistoryLanded(1);
        await vi.advanceTimersByTimeAsync(200);
        expect(tabKeptInFront("node-1", "history-block-1")).toBe("live-block");
        noteHistoryLanded(2);
        await vi.advanceTimersByTimeAsync(200);
        expect(tabKeptInFront("node-1", "history-block-1")).toBeUndefined();
    });

    it("shows History after a while even when it is still loading", async () => {
        void openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(3) });
        await vi.advanceTimersByTimeAsync(KEPT_AT_MOST_MS);
        expect(tabKeptInFront("node-1", "history-block-1")).toBeUndefined();
    });

    it("leaves the conversation in front when the person moved on meanwhile", async () => {
        let left = false;
        void openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(4), left: () => left });
        await vi.advanceTimersByTimeAsync(100);
        left = true;
        noteHistoryLanded(4);
        await vi.advanceTimersByTimeAsync(200);
        expect(setActiveBlockInStack).toHaveBeenCalledWith(expect.anything(), "node-1", "live-block");
        expect(tabKeptInFront("node-1", "history-block-1")).toBeUndefined();
    });

    describe("the presses of Up made while the conversation is still in front", () => {
        let pressed = 0;
        let left = false;
        beforeEach(() => {
            [pressed, left] = [0, false];
            void openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(8), left: () => left, further: () => pressed });
        });
        it("go on in History from the message it landed on", async () => {
            await vi.advanceTimersByTimeAsync(100);
            pressed = 2;
            expect(previous).not.toHaveBeenCalled();
            noteHistoryLanded(8);
            await vi.advanceTimersByTimeAsync(200);
            expect(previous).toHaveBeenCalledTimes(2);
            expect(tabKeptInFront("node-1", "history-block-1")).toBeUndefined();
        });

        it("count up to the moment History shows", async () => {
            await vi.advanceTimersByTimeAsync(100);
            pressed = 1;
            noteHistoryLanded(8);
            await vi.advanceTimersByTimeAsync(20);
            expect(tabKeptInFront("node-1", "history-block-1")).toBe("live-block");
            pressed = 3;
            await vi.advanceTimersByTimeAsync(200);
            expect(previous).toHaveBeenCalledTimes(3);
        });

        it.each([
            ["the person moved on in the conversation", () => void (left = true)],
            ["they chose a third tab", () => void (pane.activeBlockId = "third-block")],
        ])("are dropped when %s", async (_what, move) => {
            await vi.advanceTimersByTimeAsync(100);
            pressed = 2;
            move();
            noteHistoryLanded(8);
            await vi.advanceTimersByTimeAsync(200);
            expect(previous).not.toHaveBeenCalled();
        });
    });

    describe("a History that takes long to come up", () => {
        it("leaves the keys to the conversation until it can take a press itself, also past the time that is kept in front", async () => {
            forget();
            let pressed = 0;
            const done = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(20), further: () => pressed });
            await vi.advanceTimersByTimeAsync(100);
            expect(pane.activeBlockId).toBe("history-block-1");
            expect(keysBlockOf("history-block-1")).toBe("live-block");
            pressed = 1;
            await vi.advanceTimersByTimeAsync(KEPT_AT_MOST_MS + 500);
            expect(tabKeptInFront("node-1", "history-block-1")).toBeUndefined();
            expect(keysBlockOf("history-block-1")).toBe("live-block");
            pressed = 2;
            historyIsUp();
            await vi.advanceTimersByTimeAsync(200);
            await done;
            expect(previous).toHaveBeenCalledTimes(2);
            expect(keysBlockOf("history-block-1")).toBe("history-block-1");
        });

        it("gives the conversation back at once when the person moves on, and moves nothing later", async () => {
            forget();
            let left = false;
            const done = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(21), left: () => left, further: () => 2 });
            await vi.advanceTimersByTimeAsync(100);
            noteHistoryLanded(21);
            await vi.advanceTimersByTimeAsync(100);
            left = true;
            await vi.advanceTimersByTimeAsync(100);
            await done;
            expect(setActiveBlockInStack).toHaveBeenCalledWith(expect.anything(), "node-1", "live-block");
            historyIsUp();
            await vi.advanceTimersByTimeAsync(500);
            expect(previous).not.toHaveBeenCalled();
        });

        it("a new Up after moving on opens History again, once the first one has ended", async () => {
            let left = false;
            setActiveBlockInStack.mockImplementation((_model, _node, id: string) => (pane.activeBlockId = id));
            const first = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(22), left: () => left });
            await vi.advanceTimersByTimeAsync(50);
            left = true;
            getObjectValue.mockImplementation((ref: string) => (ref === "block:history-block-1" ? { meta: { "agent:historyTabFor": "agent-1" } } : undefined));
            const second = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(23), left: () => false });
            noteHistoryLanded(22);
            await vi.advanceTimersByTimeAsync(200);
            await first;
            noteHistoryLanded(23);
            await vi.advanceTimersByTimeAsync(200);
            await second;
            expect(pane.activeBlockId).toBe("history-block-1");
            expect(setBlockMeta).toHaveBeenLastCalledWith("history-block-1", { "agent:historyAt": at(23) });
        });
    });

    it("leaves the person on a third tab they chose meanwhile, whether or not they moved on in the conversation", async () => {
        void openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(7), left: () => true });
        await vi.advanceTimersByTimeAsync(100);
        pane.activeBlockId = "third-block";
        expect(tabKeptInFront("node-1", "third-block")).toBeUndefined();
        noteHistoryLanded(7);
        await vi.advanceTimersByTimeAsync(200);
        expect(setActiveBlockInStack).not.toHaveBeenCalled();
    });

    describe("a third tab chosen before History is there", () => {
        const front = () => [pane.activeBlockId, tabKeptInFront("node-1", pane.activeBlockId)];

        it("stays in front while a new History tab is being added, and after it", async () => {
            let added: () => void = () => {};
            opening = new Promise((resolve) => (added = resolve));
            const done = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(9) });
            await vi.advanceTimersByTimeAsync(50);
            pane.activeBlockId = "third-block";
            expect(front()).toEqual(["third-block", undefined]);
            added();
            await vi.advanceTimersByTimeAsync(0);
            expect(front()).toEqual(["third-block", undefined]);
            // Nothing is waited for: History, chosen now, shows at once.
            await done;
            pane.activeBlockId = "history-block-1";
            expect(front()).toEqual(["history-block-1", undefined]);
            expect(setActiveBlockInStack).not.toHaveBeenCalled();
        });

        it("one opened just then is not taken for History", async () => {
            let added: () => void = () => {};
            opening = new Promise((resolve) => (added = resolve));
            const done = openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(10) });
            await vi.advanceTimersByTimeAsync(50);
            pane.blockStack = [...pane.blockStack, "new-block"];
            pane.activeBlockId = "new-block";
            expect(front()).toEqual(["new-block", undefined]);
            added();
            await done;
            expect(front()).toEqual(["new-block", undefined]);
        });

        it.each([
            ["with a History tab in the pane", ["live-block", "third-block", "history-block-1"]],
            ["without one", ["live-block", "third-block"]],
        ])("before the open is even asked for, %s: nothing is opened or moved", async (_what, stack) => {
            pane.blockStack = stack;
            pane.activeBlockId = "third-block";
            getObjectValue.mockImplementation((ref: string) => (ref === "block:history-block-1" ? { meta: { "agent:historyTabFor": "agent-1" } } : undefined));
            await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(11) });
            expect(front()).toEqual(["third-block", undefined]);
            expect([openBlockInStack, setActiveBlockInStack, setBlockMeta].map((f) => f.mock.calls.length)).toEqual([0, 0, 0]);
        });
    });

    it("lets go of the conversation at once when History could not be opened", async () => {
        openBlockInStack.mockRejectedValue(new Error("boom"));
        await openOrFocusHistoryTab({ currentBlockId: "live-block", agentId: "agent-1", at: at(5) });
        expect(tabKeptInFront("node-1", "history-block-1")).toBeUndefined();
        expect(pushNotification).toHaveBeenCalled();
    });
});
