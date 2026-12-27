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
import { openOrFocusHistoryTab, returnToConversation } from "./open-history-tab";

const getNodeByBlockId = vi.fn();
const openBlockInStack = vi.fn();
const setActiveBlockInStack = vi.fn();
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({ getNodeByBlockId }),
    openBlockInStack: (...args: unknown[]) => openBlockInStack(...args),
    setActiveBlockInStack: (...args: unknown[]) => setActiveBlockInStack(...args),
}));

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

    it("shows the conversation's tab again, and does nothing when it has been closed", () => {
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["live-block", "history-block"] } });
        returnToConversation("history-block", "live-block");
        expect(setActiveBlockInStack).toHaveBeenCalledWith(expect.anything(), "node-1", "live-block");
        expect(scheduleLeafRevealLift).toHaveBeenCalled();

        setActiveBlockInStack.mockClear();
        getNodeByBlockId.mockReturnValue({ id: "node-1", data: { blockStack: ["history-block"] } });
        returnToConversation("history-block", "live-block");
        expect(setActiveBlockInStack).not.toHaveBeenCalled();
    });
});
