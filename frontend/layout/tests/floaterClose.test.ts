// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Closing the last pane of a floating window hides the window before srv is asked. A close srv does not do must bring
// the window back with its pane, or the pane (maybe a running agent) goes on where nobody can see it.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSignal } from "solid-js";
import type { SignalAtom } from "@/util/util";

const floater = vi.hoisted(() => ({ hide: vi.fn(), show: vi.fn() }));
vi.mock("@/app/workspace/floater-hide", () => ({
    floaterLabelOfThisPage: () => "floating-test",
    hideThisFloater: floater.hide,
    showThisFloater: floater.show,
}));

const layoutStateSignals = new Map<string, SignalAtom<LayoutState>>();

vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: { rpcCall: async () => ({ applied: true, version: Number.MAX_SAFE_INTEGER }) },
}));

vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (_otype: string, oid: string) => oid,
        getMuxObjectAtom: (oid: string) => {
            if (!layoutStateSignals.has(oid)) {
                const [get, set] = createSignal<LayoutState>({ otype: "layout", oid, version: 1, meta: {} } as LayoutState);
                layoutStateSignals.set(oid, Object.assign(() => get(), { _set: set }) as unknown as SignalAtom<LayoutState>);
            }
            return layoutStateSignals.get(oid);
        },
        getObjectValue: (oref: string) => layoutStateSignals.get(oref)?.(),
        setObjectValue: (value: LayoutState) => layoutStateSignals.get(value.oid)?._set(value),
    },
    getSettingsKeyAtom: () => createSignal(0.75)[0],
    globalStore: {
        get: (accessor: unknown) => (typeof accessor === "function" ? accessor() : undefined),
        set: (setter: { _set?: (value: unknown) => void } | undefined, value: unknown) => setter?._set?.(value),
    },
}));

vi.mock("@/app/store/focusManager", () => ({
    focusManager: { requestNodeFocus: () => {}, refocusNode: () => {}, ensureSelectionFocused: () => {}, claimFocusOnMount: () => {} },
}));

import { LayoutModel } from "@/layout/lib/layoutModel";
import { closeNode } from "@/layout/lib/layoutMagnify";
import { newLayoutNode } from "@/layout/lib/layoutNode";

let model: LayoutModel;

beforeEach(() => {
    layoutStateSignals.clear();
    floater.hide.mockClear();
    floater.show.mockClear();
    const [getTab] = createSignal<Tab>({ otype: "tab", oid: "tab-1", version: 1, meta: {}, name: "t", layoutstate: "layout-1", blockids: [] });
    model = new LayoutModel(getTab);
    model.displayContainerRef.current = { getBoundingClientRect: () => ({ top: 0, left: 0, width: 800, height: 600 }) } as unknown as HTMLDivElement;
    model.treeState.rootNode = newLayoutNode(undefined, undefined, undefined, { blockId: "A" });
    model.updateTree();
});

afterEach(() => model.dispose());

describe("closing the last pane of a floating window", () => {
    it("shows the window again with its pane when the close fails", async () => {
        model.onNodeDelete = () => Promise.reject(new Error("srv is not answering"));
        await expect(closeNode(model, model.treeState.rootNode!.id)).rejects.toThrow("srv is not answering");
        expect(floater.hide).toHaveBeenCalledTimes(1);
        expect(floater.show).toHaveBeenCalledTimes(1);
        expect(model.treeState.rootNode?.data?.blockId).toBe("A");
    });

    it("leaves it hidden when the close works", async () => {
        model.onNodeDelete = () => Promise.resolve();
        await closeNode(model, model.treeState.rootNode!.id);
        expect(floater.hide).toHaveBeenCalledTimes(1);
        expect(floater.show).not.toHaveBeenCalled();
    });
});
