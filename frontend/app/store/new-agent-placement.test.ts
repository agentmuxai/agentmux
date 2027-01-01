import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    treeReducer: vi.fn(),
    createBlockService: vi.fn((..._args: unknown[]) => Promise.resolve("new-1")),
    focused: null as { id: string; data: { blockId: string } } | null,
    targetNode: null as { id: string; minimized?: boolean } | null,
    rect: undefined as { width: number; height: number } | undefined,
    magnifiedNodeId: undefined as string | undefined,
    floatRequested: false,
    openFloating: vi.fn(() => Promise.resolve("floating-1")),
    notePaneOpen: vi.fn(),
}));

vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({
        focusedNode: () => h.focused,
        getNodeRectById: () => h.rect,
        gapSizePx: () => 3,
        treeReducer: h.treeReducer,
        getNodeByBlockId: (blockId: string) => (blockId === "anchor" ? h.targetNode : undefined),
        treeState: { get magnifiedNodeId() { return h.magnifiedNodeId; } },
    }),
    LayoutTreeActionType: { InsertNode: "insert", SplitHorizontal: "sh", SplitVertical: "sv", ReplaceNode: "replace" },
    newLayoutNode: () => ({}),
}));
vi.mock("@/layout/lib/types", () => ({
    DefaultNodeSize: 10,
    LayoutTreeActionType: {
        ComputeMove: "computemove",
        Move: "move",
        MoveToEdge: "movetoedge",
        Swap: "swap",
        SetPendingAction: "setpending",
        CommitPendingAction: "commitpending",
        ClearPendingAction: "clearpending",
        Stay: "stay",
        ResizeNode: "resize",
        InsertNode: "insert",
        InsertNodeAtIndex: "insertatindex",
        DeleteNode: "delete",
        FocusNode: "focus",
        MagnifyNodeToggle: "magnify",
        ClearTree: "clear",
        ReplaceNode: "replace",
        SplitHorizontal: "splithorizontal",
        SplitVertical: "splitvertical",
        Minimize: "minimize",
        Restore: "restore",
        StackPush: "stackpush",
        StackMove: "stackmove",
        StackActivate: "stackactivate",
    },
}));
vi.mock("./services", () => ({ ObjectService: { CreateBlock: (...args: unknown[]) => h.createBlockService(...args) } }));
vi.mock("./shortcuts-recent", () => ({ recordBlockOpened: vi.fn() }));
vi.mock("./pane-open-marks", () => ({
    notePaneOpen: (blockId: string, startedAt: number) => h.notePaneOpen(blockId, startedAt),
}));
vi.mock("./float-modifier", () => ({ takeFloatRequest: () => h.floatRequested }));
vi.mock("./open-floating", () => ({ openBlockFloating: () => h.openFloating() }));
vi.mock("@/util/util", () => ({ fireAndForget: vi.fn() }));

import { bestFitSplitOrientation, createNewAgentBlock } from "./block-layout-actions";

const def = { meta: { view: "agent" } } as BlockDef;

beforeEach(() => {
    h.focused = { id: "node-1", data: { blockId: "anchor" } };
    h.targetNode = { id: "node-1" };
    h.rect = { width: 1000, height: 600 };
    h.magnifiedNodeId = undefined;
    h.floatRequested = false;
    vi.clearAllMocks();
});

describe("best-fit New Agent placement", () => {
    it("splits a wide anchor horizontally", () => {
        expect(bestFitSplitOrientation({ width: 1600, height: 800 }, 3, 128)).toBe("horizontal");
    });

    it("splits a tall anchor vertically", () => {
        expect(bestFitSplitOrientation({ width: 800, height: 1600 }, 3, 128)).toBe("vertical");
    });

    it("uses the stable horizontal tie-breaker and still chooses when the window is too small", () => {
        expect(bestFitSplitOrientation({ width: 256, height: 256 }, 3, 128)).toBe("horizontal");
        expect(bestFitSplitOrientation({ width: 80, height: 80 }, 3, 128)).toBe("horizontal");
    });

    it("splits the focused pane and focuses the created block", async () => {
        await createNewAgentBlock(def);
        expect(h.createBlockService).toHaveBeenCalledOnce();
        expect(h.treeReducer).toHaveBeenCalledWith(
            expect.objectContaining({ type: "sh", targetNodeId: "node-1", position: "after", focused: true })
        );
        expect(h.notePaneOpen).toHaveBeenCalledWith("new-1", expect.any(Number));
    });

    it("falls back to the existing placement when the anchor is absent", async () => {
        h.focused = null;
        await createNewAgentBlock(def);
        expect(h.createBlockService).toHaveBeenCalledOnce();
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
    });

    it("falls back when the focused pane is minimized", async () => {
        h.targetNode = { id: "node-1", minimized: true };
        await createNewAgentBlock(def);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
    });

    it("falls back when the active tab has a maximized pane", async () => {
        h.magnifiedNodeId = "node-1";
        await createNewAgentBlock(def);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
    });

    it("falls back when the focused node is an ephemeral overlay", async () => {
        h.focused = { id: "overlay", data: { blockId: "anchor" } };
        h.targetNode = null;
        await createNewAgentBlock(def);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
    });

    it("preserves a pending floating request", async () => {
        h.floatRequested = true;
        await expect(createNewAgentBlock(def)).resolves.toBe("floating-1");
        expect(h.treeReducer).not.toHaveBeenCalled();
        expect(h.openFloating).toHaveBeenCalledOnce();
    });
});
