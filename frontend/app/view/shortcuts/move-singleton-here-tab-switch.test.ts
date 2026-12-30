// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The person goes to another window tab while the move waits for the pane to arrive: it still finishes in the tab it
// started in.

import { beforeEach, describe, expect, it, vi } from "vitest";

const win = vi.hoisted(() => {
    const state = { active: "tab-a", blocks: {} as Record<string, string[]> };
    const models = new Map<string, any>();
    const model = (tabId: string) => {
        if (!models.has(tabId)) {
            models.set(tabId, {
                tabAtom: () => ({ oid: tabId }),
                getNodeByBlockId: (blockId: string) =>
                    state.blocks[tabId]?.includes(blockId) ? { id: `node-of-${blockId}`, data: { blockId } } : undefined,
                focusNode: vi.fn(),
            });
        }
        return models.get(tabId);
    };
    return { state, models, model, shown: vi.fn(), closed: vi.fn(), moved: vi.fn() };
});

vi.mock("@/app/store/global", () => ({
    atoms: { activeTabId: () => win.state.active, workspace: () => ({ oid: "ws" }) },
}));
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => win.model(win.state.active),
    getLayoutModelForTabById: (tabId: string) => win.model(tabId),
    tabOfBlock: (blockId: string) => Object.keys(win.state.blocks).find((t) => win.state.blocks[t].includes(blockId)),
    moveBlockInStack: vi.fn(),
    closeBlockInStack: async (model: any, nodeId: string, blockId: string) => win.closed(model.tabAtom().oid, blockId),
}));
vi.mock("@/layout/lib/stackMembers", () => ({ effectiveStack: (data: { blockId: string }) => [data.blockId] }));
vi.mock("@/app/util/reveal-block", () => ({
    findOpenBlockByView: async () => "open-block",
    showBlockInPane: (model: any, _node: unknown, blockId: string) => win.shown(model.tabAtom().oid, blockId),
}));
vi.mock("@/app/workspace/floater-panes", () => ({ redockFloaterPane: async () => win.moved() }));
vi.mock("@/util/logger", () => ({ Logger: { warn: vi.fn() } }));

import { closeInOwnTab, moveOpenPaneHere } from "./move-singleton-here";

beforeEach(() => {
    win.state.active = "tab-a";
    win.state.blocks = { "tab-a": ["own-block"], "tab-b": ["open-block"] };
    win.models.clear();
    vi.clearAllMocks();
});

/** The pane arrives in tab-a; `whileWaiting` runs first, as the person would act during the wait. */
function arrivesAfter(whileWaiting: () => void) {
    win.moved.mockImplementation(() => {
        whileWaiting();
        win.state.blocks = { "tab-a": ["own-block", "open-block"], "tab-b": [] };
    });
}

const move = () => moveOpenPaneHere("own-block", "settings", () => closeInOwnTab("own-block"));

describe("moveOpenPaneHere, with the window tab switched during the wait", () => {
    it("closes this pane's tab and shows the moved pane in the tab it started in, without focusing it", async () => {
        arrivesAfter(() => (win.state.active = "tab-b"));

        expect(await move()).toBe(true);

        expect(win.closed).toHaveBeenCalledExactlyOnceWith("tab-a", "own-block");
        expect(win.shown).toHaveBeenCalledExactlyOnceWith("tab-a", "open-block");
        expect(win.model("tab-a").focusNode).not.toHaveBeenCalled();
        expect(win.model("tab-b").focusNode).not.toHaveBeenCalled();
    });

    it("focuses the moved pane when the person is still on that tab", async () => {
        arrivesAfter(() => {});

        expect(await move()).toBe(true);

        expect(win.model("tab-a").focusNode).toHaveBeenCalledExactlyOnceWith("node-of-open-block");
    });

    it("works in this pane's tab when the person left before the move began", async () => {
        win.state.active = "tab-b";
        arrivesAfter(() => {});

        expect(await move()).toBe(true);

        expect(win.closed).toHaveBeenCalledExactlyOnceWith("tab-a", "own-block");
        expect(win.shown).toHaveBeenCalledExactlyOnceWith("tab-a", "open-block");
    });
});
