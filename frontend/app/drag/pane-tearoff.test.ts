// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A pane dragged out by its header tears off with ALL of its tabs
// (RCA_WHOLE_PANE_TEAROFF_MOVES_ONLY_THE_VISIBLE_TAB_2026_10_19).

import { beforeEach, describe, expect, it, vi } from "vitest";

const { removeMovedBlock, svc, redockFloaterPane } = vi.hoisted(() => ({
    removeMovedBlock: vi.fn(),
    svc: {
        GetWorkspace: vi.fn(),
        DeleteWorkspace: vi.fn(),
        CreateTab: vi.fn(),
        MoveTabToWorkspace: vi.fn(),
        SetActiveTab: vi.fn(),
    },
    redockFloaterPane: vi.fn(),
}));
vi.mock("@/layout/lib/layoutMagnify", () => ({ removeMovedBlock: (...a: unknown[]) => removeMovedBlock(...a) }));
vi.mock("@/app/store/services", () => ({ WorkspaceService: svc }));
vi.mock("@/app/workspace/floater-panes", () => ({ redockFloaterPane: (...a: unknown[]) => redockFloaterPane(...a) }));

import { paneDragPayload, paneTearOffOf, removeTornOffPane, rollBackPaneTearOff } from "./pane-tearoff";

const leaf = (data: Record<string, unknown>) => ({ id: "n1", data }) as never;

describe("paneDragPayload", () => {
    it("names every tab of a pane that has several, for the window it is dropped on", () => {
        expect(paneDragPayload({ blockId: "b", members: ["a", "b"] })).toEqual({ blockId: "b", members: ["a", "b"] });
    });

    it("is just the block for a pane with one tab", () => {
        expect(paneDragPayload({ blockId: "a", members: ["a"] })).toEqual({ blockId: "a" });
    });
});

describe("paneTearOffOf", () => {
    it("carries every tab of a stacked pane in order, with the visible one as blockId", () => {
        const t = paneTearOffOf(leaf({ blockId: "b", blockStack: ["a", "b", "c"], activeBlockId: "b" }));
        expect(t).toEqual({ blockId: "b", members: ["a", "b", "c"] });
    });

    it("is just the block for a pane with one tab", () => {
        expect(paneTearOffOf(leaf({ blockId: "a" }))).toEqual({ blockId: "a", members: ["a"] });
        expect(paneTearOffOf(leaf({ blockId: "a", blockStack: ["a"], activeBlockId: "a" }))).toEqual({
            blockId: "a",
            members: ["a"],
        });
    });

    it("falls back to the visible block when a stale stack does not list it", () => {
        expect(paneTearOffOf(leaf({ blockId: "z", blockStack: ["a", "b"] }))).toEqual({ blockId: "z", members: ["z"] });
    });

    it("is null for a node with no block", () => {
        expect(paneTearOffOf(undefined)).toBeNull();
        expect(paneTearOffOf(leaf({ blockId: "" }))).toBeNull();
    });

    it("does not alias the node's own stack", () => {
        const data = { blockId: "a", blockStack: ["a", "b"] };
        const t = paneTearOffOf(leaf(data))!;
        t.members.push("x");
        expect(data.blockStack).toEqual(["a", "b"]);
    });
});

describe("removeTornOffPane", () => {
    beforeEach(() => removeMovedBlock.mockReset());

    it("removes each tab from the source layout, in order", () => {
        const model = {} as never;
        removeTornOffPane(model, ["a", "b", "c"]);
        expect(removeMovedBlock.mock.calls).toEqual([
            [model, "a"],
            [model, "b"],
            [model, "c"],
        ]);
    });
});

describe("rollBackPaneTearOff", () => {
    beforeEach(() => {
        svc.GetWorkspace.mockReset().mockImplementation(async (id: string) => ({ tabids: id === "nw" ? ["ft"] : ["st"] }));
        svc.DeleteWorkspace.mockReset().mockResolvedValue(undefined);
        svc.CreateTab.mockReset().mockResolvedValue("spare-tab");
        svc.MoveTabToWorkspace.mockReset().mockResolvedValue(undefined);
        svc.SetActiveTab.mockReset().mockResolvedValue(undefined);
        redockFloaterPane.mockReset().mockResolvedValue({ redocked: true });
    });

    it("redocks the whole stack into the source tab, with the visible tab, then deletes the new workspace", async () => {
        const ok = await rollBackPaneTearOff({ blockId: "b", members: ["a", "b", "c"] }, "nw", "st", "sw");
        expect(ok).toBe(true);
        expect(redockFloaterPane).toHaveBeenCalledWith(
            { blockId: "a", members: ["a", "b", "c"], activeBlockId: "b" },
            { tabId: "ft", workspaceId: "nw" },
            { tabId: "st", workspaceId: "sw" }
        );
        expect(svc.DeleteWorkspace).toHaveBeenCalledWith("nw");
    });

    it("moves the torn-off tab back to the window when the pane's own window tab closed with it", async () => {
        // The pane was alone in its tab and the window had another, so srv closed the tab: nothing to redock into.
        svc.GetWorkspace.mockImplementation(async (id: string) => ({ tabids: id === "nw" ? ["ft"] : ["other"] }));
        const ok = await rollBackPaneTearOff({ blockId: "a", members: ["a"] }, "nw", "st", "sw");
        expect(ok).toBe(true);
        expect(redockFloaterPane).not.toHaveBeenCalled();
        // A workspace keeps at least one tab, so the new one gets a second before its first leaves.
        expect(svc.CreateTab).toHaveBeenCalledWith("nw", "", false, false);
        expect(svc.MoveTabToWorkspace).toHaveBeenCalledWith("ft", "nw", "sw");
        expect(svc.SetActiveTab).toHaveBeenCalledWith("sw", "ft");
        const [moved] = svc.MoveTabToWorkspace.mock.invocationCallOrder;
        expect(svc.DeleteWorkspace.mock.invocationCallOrder[0]).toBeGreaterThan(moved);
    });

    it("redocks into a source tab that is pinned", async () => {
        svc.GetWorkspace.mockImplementation(async (id: string) =>
            id === "nw" ? { tabids: ["ft"] } : { tabids: [], pinnedtabids: ["st"] }
        );
        await rollBackPaneTearOff({ blockId: "a", members: ["a"] }, "nw", "st", "sw");
        expect(redockFloaterPane).toHaveBeenCalled();
        expect(svc.MoveTabToWorkspace).not.toHaveBeenCalled();
    });

    it("keeps the new workspace and reports false when the tabs cannot go back", async () => {
        redockFloaterPane.mockRejectedValue(new Error("source tab gone"));
        const ok = await rollBackPaneTearOff({ blockId: "a", members: ["a"] }, "nw", "st", "sw");
        expect(ok).toBe(false);
        expect(svc.DeleteWorkspace).not.toHaveBeenCalled();
    });
});
