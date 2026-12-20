// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Factory detail panel: switching the selected gate re-derives its words (the Show keeps its
 * children across gate-to-gate changes), the gate's button names the stage it actually opens, and a
 * multi-source stage's median is labelled approximate.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { FactoryDetail } from "./factory-instance";
import type { FactoryGate, FactoryNode } from "./factory-graph";

afterEach(() => cleanup());

function gate(id: string, count: number | null, stored: Partial<FactoryGate> = {}): FactoryGate {
    return { id, afterNodeId: "specd", count, tracked: count !== null, label: "", who: "", needs: "", resetsOn: "", ...stored } as FactoryGate;
}

function node(sources: string[], medianTokens: number): FactoryNode {
    return {
        id: "waiting",
        sources,
        stage: { id: "waiting", name: "Waiting" },
        count: 3,
        held: 0,
        oldestUpdatedAt: null,
        medianTokens,
        drone: null,
    } as unknown as FactoryNode;
}

const afterNode = node(["specd"], 10);

function mount(props: { gate: FactoryGate | null; node: FactoryNode | null }) {
    return createRoot(() => {
        const [gateSig, setGate] = createSignal<FactoryGate | null>(props.gate);
        const [nodeSig] = createSignal<FactoryNode | null>(props.node);
        const view = render(() => (
            <FactoryDetail node={nodeSig()} gate={gateSig()} afterNode={afterNode} now={0} onOpenStage={() => undefined} onOpenDrone={() => undefined} />
        ));
        return { view, setGate };
    });
}

describe("the gate detail panel", () => {
    it("shows each selected gate's own words, not the first gate's", () => {
        const { view, setGate } = mount({ gate: gate("spec-approval", 2), node: null });
        const heading = () => view.container.querySelector(".factory-detail h3")?.textContent;
        expect(heading()).toBe("Spec approval");
        expect(view.container.textContent).toContain("waits for your word");
        setGate(gate("checks", 5));
        expect(heading()).toBe("Checks");
        expect(view.container.textContent).toContain("waits for its checks");
        expect(view.container.textContent).toContain("5 waiting");
    });

    it("speaks a stored-graph gate in its own label and who/needs, never raw keys", () => {
        const stored = gate("outline-approval", null, { label: "Outline approval", who: "person", needs: "marks", resetsOn: "new_head" });
        const { view } = mount({ gate: stored, node: null });
        expect(view.container.querySelector(".factory-detail h3")?.textContent).toBe("Outline approval");
        expect(view.container.textContent).toContain("marked by hand");
        expect(view.container.textContent).toContain("clears on a new pull request head");
        expect(view.container.textContent).not.toContain("factory.gate.");
    });

    it("names the following stage its button opens", () => {
        const { view } = mount({ gate: gate("spec-approval", 2), node: null });
        expect(view.container.textContent).toContain("Open Waiting in Kanban");
    });
});

describe("the stage detail panel", () => {
    it("marks a multi-source stage's median approximate, and only then", () => {
        const multi = mount({ gate: null, node: node(["review", "needs"], 42) });
        expect(multi.view.container.textContent).toContain("median 42 tokens (approx.)");
        cleanup();
        const single = mount({ gate: null, node: node(["review"], 42) });
        expect(single.view.container.textContent).toContain("median 42 tokens");
        expect(single.view.container.textContent).not.toContain("(approx.)");
    });
});
