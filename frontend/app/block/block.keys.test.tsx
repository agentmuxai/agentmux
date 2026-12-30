// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A click in a pane asks the host for the keyboard, also where the caret is in the pane already. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { NodeModel } from "@/layout/index";
import { registerPaneTab } from "@/app/store/pane-tab-registry";

const reclaim = vi.hoisted(() => vi.fn((_label: string) => Promise.resolve()));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ reclaimWindowFocus: reclaim }) }));
vi.mock("@/app/store/window-appearance", () => ({ currentWindowTheme: () => "default", settledWindowTheme: () => "default" }));
vi.mock("@/store/mos", () => ({
    getMuxObjectAtom: () => () => ({ meta: { view: "box" } }),
    makeORef: (_otype: string, oid: string) => oid,
    useMuxObjectValue: () => [() => ({ meta: { view: "box" } }), () => {}],
}));
vi.mock("@/app/store/block-layout-actions", () => ({}));
vi.mock("@/app/store/tab-actions", () => ({}));
vi.mock("@/store/global", () => ({ atoms: {}, counterInc: () => {}, getSettingsKeyAtom: () => () => undefined }));
const registry = new Map<string, unknown>();
vi.mock("@/app/store/block-component-models", () => ({ blockComponentModelMap: registry }));
vi.mock("@/app/store/block-component-registry", () => ({
    getBlockComponentModel: (id: string) => registry.get(id),
    registerBlockComponentModel: (id: string, bcm: unknown) => void registry.set(id, bcm),
    unregisterBlockComponentModel: (id: string) => void registry.delete(id),
}));
vi.mock("@/app/block/pane-tab-visibility", () => ({ usePaneTabVisibility: () => () => "active" }));
vi.mock("@/app/block/block-registry", () => ({}));
vi.mock("./blockframe", () => ({
    BlockFrame: (props: { nodeModel: NodeModel; blockModel: any; children?: any }) => (
        <div data-blockid={props.nodeModel.blockId} onClick={() => props.blockModel.onClick()} onFocusIn={(e) => props.blockModel.onFocusCapture(e)}>
            {props.children}
        </div>
    ),
}));
vi.mock("@/app/view/agent/hooks/useSubagentBackfillGate", () => ({ useSubagentBackfillGate: () => () => true }));
vi.mock("@/app/view/agent/pane-requests/PaneRequestDock", () => ({ PaneRequestModals: () => null }));
vi.mock("@/element/ModalLayer", () => ({ ModalLayer: (p: { children: any }) => <div>{p.children}</div> }));
// getLayoutModelForStaticTab: a focus check on a later animation frame asks which pane is selected.
vi.mock("@/layout/index", () => ({ useDebouncedNodeInnerRect: () => () => undefined, getLayoutModelForStaticTab: () => undefined }));
vi.mock("@/app/platform/ipc", () => ({ invokeCommand: () => Promise.resolve() }));

registerPaneTab({
    apiVersion: 1,
    view: "box",
    label: "Box",
    icon: "b",
    create: () => ({ component: () => (<textarea data-testid="box" />) as any }),
});

afterEach(() => {
    cleanup();
    registry.clear();
});

describe("a click in the message box", () => {
    it("asks for the keyboard when the box has the caret already, as after an upgrade", async () => {
        const { Block } = await import("./block");
        const nodeModel = { blockId: "b1", isFocused: () => true, disablePointerEvents: () => false, focusNode: () => {} } as unknown as NodeModel;
        render(() => <Block nodeModel={nodeModel} preview={false} />);
        const box = await screen.findByTestId("box");
        box.focus();
        expect(document.activeElement).toBe(box);
        reclaim.mockClear();

        // A click there moves no focus, so the browser fires no focus event.
        fireEvent.click(box);

        expect(reclaim).toHaveBeenCalledTimes(1);
        expect(reclaim).toHaveBeenCalledWith("main");
    });
});
