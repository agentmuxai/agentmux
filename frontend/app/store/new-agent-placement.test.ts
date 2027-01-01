import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    treeReducer: vi.fn(),
    createBlockService: vi.fn((..._args: unknown[]) => Promise.resolve("new-1")),
    focused: null as { id: string; data: { blockId: string } } | null,
    targetNode: null as { id: string; minimized?: boolean; data?: { blockId?: string } } | null,
    rect: undefined as { width: number; height: number } | undefined,
    magnifiedNodeId: undefined as string | undefined,
    magnifyNodeToggle: vi.fn(),
    floatRequested: false,
    browser: false,
    openFloating: vi.fn(() => Promise.resolve("floating-1")),
    notePaneOpen: vi.fn(),
    minExtentPx: vi.fn((node: { data?: { blockId?: string } }, axis: string) => {
        if (h.browser && node.data?.blockId === "browser" && axis === "row") return 253;
        return 128;
    }),
}));

vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({
        focusedNode: () => h.focused,
        getNodeRectById: () => h.rect,
        gapSizePx: () => 3,
        treeReducer: h.treeReducer,
        magnifyNodeToggle: h.magnifyNodeToggle,
        getNodeByBlockId: (blockId: string) => (blockId === "anchor" ? h.targetNode : undefined),
        treeState: { get magnifiedNodeId() { return h.magnifiedNodeId; } },
    }),
    LayoutTreeActionType: { InsertNode: "insert", SplitHorizontal: "sh", SplitVertical: "sv", ReplaceNode: "replace" },
    newLayoutNode: () => ({}),
}));
vi.mock("@/layout/lib/types", () => ({
    FlexDirection: { Row: "row", Column: "column" },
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
vi.mock("@/layout/lib/layoutResize", () => ({
    MinNodeSizePx: 128,
    MinBrowserPaneWidthPx: 250,
    isBrowserBlock: vi.fn(),
    minExtentPx: (...args: unknown[]) => h.minExtentPx(args[0] as { data?: { blockId?: string } }, String(args[1])),
}));
vi.mock("./services", () => ({ ObjectService: { CreateBlock: (...args: unknown[]) => h.createBlockService(...args) } }));
vi.mock("./shortcuts-recent", () => ({ recordBlockOpened: vi.fn() }));
vi.mock("./pane-open-marks", () => ({
    notePaneOpen: (blockId: string, startedAt: number) => h.notePaneOpen(blockId, startedAt),
}));
vi.mock("./float-modifier", () => ({ takeFloatRequest: () => h.floatRequested }));
vi.mock("./open-floating", () => ({ openBlockFloating: () => h.openFloating() }));
vi.mock("@/util/util", () => ({ fireAndForget: vi.fn() }));

import { bestFitSplitOrientation, createNewPaneBlock } from "./block-layout-actions";

const def = { meta: { view: "agent" } } as BlockDef;
const browserDef = { meta: { view: "browser" } } as BlockDef;

beforeEach(() => {
    h.focused = { id: "node-1", data: { blockId: "anchor" } };
    h.targetNode = { id: "node-1" };
    h.rect = { width: 1000, height: 600 };
    h.magnifiedNodeId = undefined;
    h.magnifyNodeToggle.mockClear();
    h.floatRequested = false;
    h.browser = false;
    vi.clearAllMocks();
});

describe("best-fit person-started pane placement", () => {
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

    it("uses separate width and height floors for browser panes", () => {
        expect(bestFitSplitOrientation({ width: 450, height: 400 }, 3, 253, 128)).toBe("vertical");
        expect(bestFitSplitOrientation({ width: 450, height: 400 }, 3, 128, 128)).toBe("horizontal");
    });

    it("splits the focused pane and focuses the created block", async () => {
        await createNewPaneBlock(def);
        expect(h.createBlockService).toHaveBeenCalledOnce();
        expect(h.treeReducer).toHaveBeenCalledWith(
            expect.objectContaining({
                type: "sh",
                targetNodeId: "node-1",
                position: "after",
                focused: true,
                sizeFraction: 0.5,
            })
        );
        expect(h.notePaneOpen).toHaveBeenCalledWith("new-1", expect.any(Number));
    });

    it("uses a browser width floor when choosing the split", async () => {
        h.browser = true;
        h.targetNode = { id: "node-1", data: { blockId: "browser" } };
        h.rect = { width: 450, height: 400 };
        await createNewPaneBlock(def);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "sv", sizeFraction: 0.5 }));
    });

    it("accounts for a browser pane's own width floor", async () => {
        h.rect = { width: 450, height: 400 };
        await createNewPaneBlock(browserDef);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "sv", sizeFraction: 0.5 }));
    });

    it("keeps a terminal's equal floors eligible for a left/right split", async () => {
        h.targetNode = { id: "node-1", data: { blockId: "terminal" } };
        h.rect = { width: 450, height: 400 };
        await createNewPaneBlock(def);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "sh", sizeFraction: 0.5 }));
    });

    it("falls back to the existing placement when the anchor is absent", async () => {
        h.focused = null;
        await createNewPaneBlock(def);
        expect(h.createBlockService).toHaveBeenCalledOnce();
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
    });

    it("falls back when the focused pane is minimized", async () => {
        h.targetNode = { id: "node-1", minimized: true };
        await createNewPaneBlock(def);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
    });

    it("unmaximizes before best-fit splitting a maximized pane", async () => {
        h.magnifiedNodeId = "node-1";
        await createNewPaneBlock(def);
        expect(h.magnifyNodeToggle).toHaveBeenCalledWith("node-1", true, false);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "sh", focused: true, sizeFraction: 0.5 }));
    });

    it("uses the existing insertion path when a maximized pane has no tiled geometry", async () => {
        h.magnifiedNodeId = "node-1";
        h.rect = undefined;
        await createNewPaneBlock(def);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
        expect(h.createBlockService.mock.invocationCallOrder[0]).toBeLessThan(h.magnifyNodeToggle.mock.invocationCallOrder[0]);
    });

    it("falls back when the focused node is an ephemeral overlay", async () => {
        h.focused = { id: "overlay", data: { blockId: "anchor" } };
        h.targetNode = null;
        await createNewPaneBlock(def);
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
    });

    it("preserves a pending floating request", async () => {
        h.floatRequested = true;
        h.magnifiedNodeId = "node-1";
        await expect(createNewPaneBlock(def)).resolves.toBe("floating-1");
        expect(h.treeReducer).not.toHaveBeenCalled();
        expect(h.openFloating).toHaveBeenCalledOnce();
        expect(h.magnifyNodeToggle).not.toHaveBeenCalled();
    });
});
