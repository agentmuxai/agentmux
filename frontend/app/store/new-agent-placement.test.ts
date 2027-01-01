import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    treeReducer: vi.fn(),
    createBlockService: vi.fn((..._args: unknown[]) => Promise.resolve("new-1")),
    focused: null as { id: string; data: { blockId: string } } | null,
    rect: undefined as { width: number; height: number } | undefined,
}));

vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({
        focusedNode: () => h.focused,
        getNodeRectById: () => h.rect,
        gapSizePx: () => 3,
        treeReducer: h.treeReducer,
        getNodeByBlockId: (blockId: string) => (blockId === "anchor" ? { id: "node-1" } : undefined),
    }),
    LayoutTreeActionType: { InsertNode: "insert", SplitHorizontal: "sh", SplitVertical: "sv", ReplaceNode: "replace" },
    newLayoutNode: () => ({}),
}));
vi.mock("@/layout/lib/types", () => ({}));
vi.mock("./services", () => ({ ObjectService: { CreateBlock: (...args: unknown[]) => h.createBlockService(...args) } }));
vi.mock("./shortcuts-recent", () => ({ recordBlockOpened: vi.fn() }));
vi.mock("./pane-open-marks", () => ({ notePaneOpen: vi.fn() }));
vi.mock("./float-modifier", () => ({ takeFloatRequest: () => false }));
vi.mock("@/util/util", () => ({ fireAndForget: vi.fn() }));

import { bestFitSplitOrientation, createNewAgentBlock } from "./block-layout-actions";

const def = { meta: { view: "agent" } } as BlockDef;

beforeEach(() => {
    h.focused = { id: "node-1", data: { blockId: "anchor" } };
    h.rect = { width: 1000, height: 600 };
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
    });

    it("falls back to the existing placement when the anchor is absent", async () => {
        h.focused = null;
        await createNewAgentBlock(def);
        expect(h.createBlockService).toHaveBeenCalledOnce();
        expect(h.treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: "insert", focused: true }));
    });
});
