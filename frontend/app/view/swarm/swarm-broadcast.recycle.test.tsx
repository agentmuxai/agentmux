// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A typed broadcast is kept in memory only, so it holds the window's idle recycle until it is sent or the pane closes. */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";

import { recycleBlockers } from "@/app/store/recycle-blockers";
import { holdsTypedText } from "@/app/view/editor/editor-unsaved";
import { BroadcastDock, endBroadcastDraft } from "./swarm-broadcast";
import type { AgentTreeNode, SwarmViewModel } from "./swarm-model";

afterEach(() => cleanup());

const TYPED = "a broadcast is typed but not sent";
const agents = { tree: () => [] as AgentTreeNode[] };

function modelStub(): SwarmViewModel {
    const [selected] = createSignal<Set<string>>(new Set<string>());
    return { selectedBlockIdsAtom: selected, otherInstancesAtom: () => null, fleetActionInFlightAtom: () => false } as unknown as SwarmViewModel;
}

const box = (c: HTMLElement) => c.querySelector<HTMLTextAreaElement>(".swarm-broadcast-input")!;

describe("a typed broadcast and the idle recycle", () => {
    it("holds it while there is text, also with the box out of sight, until the pane closes", () => {
        const model = modelStub();
        const view = render(() => <BroadcastDock model={model} agents={agents} />);
        expect(recycleBlockers()).not.toContain(TYPED);
        fireEvent.input(box(view.container), { target: { value: "   " } });
        expect(recycleBlockers()).not.toContain(TYPED);
        fireEvent.input(box(view.container), { target: { value: "stand by" } });
        view.unmount();
        expect(recycleBlockers()).toContain(TYPED);
        endBroadcastDraft(model);
        expect(recycleBlockers()).not.toContain(TYPED);
    });
});

describe("a typed broadcast and its pane", () => {
    it("is the pane's unsaved text also with the box out of sight, until the pane closes", () => {
        const model = { ...modelStub(), blockId: "atlas-pane" } as SwarmViewModel;
        const view = render(() => <BroadcastDock model={model} agents={agents} />);
        fireEvent.input(box(view.container), { target: { value: "stand by" } });
        view.unmount();
        expect(holdsTypedText("atlas-pane")).toBe(true);
        endBroadcastDraft(model);
        expect(holdsTypedText("atlas-pane")).toBe(false);
    });
});
