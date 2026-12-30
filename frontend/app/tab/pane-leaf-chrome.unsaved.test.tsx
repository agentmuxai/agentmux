// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Typed text of a pane's tab is still there when the person comes back to it from another tab of the pane. */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, onCleanup } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { NodeModel } from "@/layout/index";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { registerUnsavedHolder } from "@/app/view/editor/editor-unsaved";
import { atlasPaneTab } from "@/app/view/atlas/atlas";
import { connectorsPaneTab } from "@/app/view/connectors/connectors";
import { dronePaneTab } from "@/app/view/drone/drone";
import { kanbanPaneTab } from "@/app/view/kanban/kanban";
import { memoryPaneTab } from "@/app/view/memory/memory";
import { settingsPaneTab } from "@/app/view/settings/settings";
import { swarmPaneTab } from "@/app/view/swarm/swarm";
import { stubPaneTab } from "@/app/block/pane-tab-test-utils";

[atlasPaneTab, connectorsPaneTab, dronePaneTab, kanbanPaneTab, memoryPaneTab, settingsPaneTab, swarmPaneTab, stubPaneTab("help", {})].forEach((tab) => registerPaneTab(tab));

const metaSignals = new Map<string, ReturnType<typeof createSignal<{ meta: { view: string } }>>>();
const metaOf = (id: string) => {
    if (!metaSignals.has(id)) metaSignals.set(id, createSignal({ meta: { view: "help" } }));
    return metaSignals.get(id)!;
};
const [stack, setStack] = createSignal<string[]>([]);

vi.mock("@/layout/lib/layoutNode", () => ({ findNode: () => ({ data: { blockStack: stack() } }) }));
vi.mock("@/app/store/global", () => ({
    MOS: { makeORef: (_otype: string, oid: string) => oid, getMuxObjectAtom: (oid: string) => metaOf(oid)[0] },
}));
vi.mock("@/app/tab/agent-mount-watch", () => ({
    expectAgentMount: () => {},
    agentMountSettled: () => {},
    agentMountForgotten: () => {},
    agentMountStalled: () => false,
}));
vi.mock("@/app/block/pane-minimized", () => ({ setBlockMinimized: () => {} }));
vi.mock("@/app/store/block-component-registry", () => ({ setKeepAliveBlockDormant: () => {} }));
vi.mock("@/app/element/PaneChrome", () => ({ renderPaneChromeShell: (_nm: NodeModel, content: unknown) => content }));
// A tab whose view keeps what is typed only in itself, as the real ones do: built again, it is empty.
vi.mock("@/app/block/block", () => ({
    resolveEffectiveViewType: (v: string) => v,
    Block: (props: { nodeModel: NodeModel }) => {
        const id = props.nodeModel.blockId;
        const [text, setText] = createSignal("");
        onCleanup(registerUnsavedHolder(id, () => (text() ? "typed text" : null)));
        // The pane's header is drawn once a tab has given its view model.
        const owner = {};
        props.nodeModel.setActiveViewModel?.({ viewType: "stand-in", blockId: id } as never, owner);
        return <input data-testid={`field-${id}`} onInput={(e) => setText(e.currentTarget.value)} />;
    },
}));

import { PaneLeafChrome } from "./pane-leaf-chrome";

afterEach(() => {
    cleanup();
    metaSignals.clear();
});

let seq = 0;

function pane(view: string, tabs: 1 | 2) {
    const [first, second] = [`${view}-${seq}`, `other-${seq++}`];
    metaOf(first)[1]({ meta: { view } });
    const [active, setActive] = createSignal(first);
    const [leafVm, setLeafVm] = createSignal<unknown>(null);
    setStack(tabs === 1 ? [first] : [first, second]);
    const nodeModel = {
        blockId: first,
        nodeId: "node-1",
        layoutModel: { localTreeStateAtom: () => stack(), treeState: { rootNode: {} } },
        activeBlockId: active,
        isMinimized: () => false,
        isMagnified: () => false,
        activeViewModel: leafVm,
        setActiveViewModel: (vm: unknown) => setLeafVm(() => vm),
    } as unknown as NodeModel;
    const { queryByTestId } = render(() => <PaneLeafChrome nodeModel={nodeModel} />);
    const field = () => queryByTestId(`field-${first}`) as HTMLInputElement | null;
    const away = () => {
        setStack([first, second]);
        setActive(second);
    };
    return { field, away, back: () => setActive(first) };
}

const type = (field: HTMLInputElement, value: string) => fireEvent.input(field, { target: { value } });

describe.each(["kanban", "swarm", "atlas", "memory", "drone", "connectors", "settings"])("a %s tab with typed text", (view) => {
    it("has it still after another tab of the pane was looked at", () => {
        const tab = pane(view, 2);
        type(tab.field()!, "half written");
        tab.away();
        tab.back();
        expect(tab.field()!.value).toBe("half written");
    });

    it("has it still when that is the pane's first other tab", () => {
        const tab = pane(view, 1);
        type(tab.field()!, "half written");
        tab.away();
        tab.back();
        expect(tab.field()!.value).toBe("half written");
    });
});

describe("a tab with nothing typed", () => {
    it("is taken down while another tab of the pane shows, as before", () => {
        const tab = pane("swarm", 2);
        tab.away();
        expect(tab.field()).toBeNull();
    });

    it("is taken down once its text is gone", () => {
        const tab = pane("drone", 2);
        type(tab.field()!, "half written");
        tab.away();
        type(tab.field()!, "");
        expect(tab.field()).toBeNull();
    });
});
