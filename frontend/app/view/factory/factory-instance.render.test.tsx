// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Factory pane's tiles and detail panel: they name stages and checkpoints and say a checkpoint's rule, and nothing about
 * tasks; switching the selected gate re-derives its words (the Show keeps its children across gate-to-gate changes).
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createRoot, createSignal, Show } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { FactoryDetail, FactoryGraph, useFactoryNarrow } from "./factory-instance";
import type { FactoryGate, FactoryNode } from "./factory-graph";

afterEach(() => cleanup());

function gate(id: string, stored: Partial<FactoryGate> = {}): FactoryGate {
    return { id, afterNodeId: "specd", label: null, who: "", needs: "", resetsOn: "", ...stored };
}

function node(drone: string | null = null): FactoryNode {
    return { id: "waiting", sources: ["specd"], stage: { id: "waiting", name: "Waiting" }, drone } as unknown as FactoryNode;
}

function mount(props: { gate: FactoryGate | null; node: FactoryNode | null; onOpenDrone?: (id: string) => void }) {
    return createRoot(() => {
        const [gateSig, setGate] = createSignal<FactoryGate | null>(props.gate);
        const [nodeSig] = createSignal<FactoryNode | null>(props.node);
        const view = render(() => <FactoryDetail node={nodeSig()} gate={gateSig()} onOpenDrone={props.onOpenDrone ?? (() => undefined)} />);
        return { view, setGate };
    });
}

/** Words a task count or a way into the task board would need. */
const TASK_WORDS = /Kanban|waiting|oldest|tokens|on hold|#\d/i;

describe("the gate detail panel", () => {
    it("shows each selected gate's own name and rule, not the first gate's", () => {
        const { view, setGate } = mount({ gate: gate("spec-approval"), node: null });
        const heading = () => view.container.querySelector(".factory-detail h3")?.textContent;
        expect(heading()).toBe("Spec approval");
        expect(view.container.textContent).toContain("waits for your word");
        setGate(gate("checks"));
        expect(heading()).toBe("Checks");
        expect(view.container.textContent).toContain("waits for its checks");
        expect(view.container.querySelector("button")).toBeNull();
    });

    it("speaks a stored-graph gate in its own label and who/needs, never raw keys", () => {
        const stored = gate("outline-approval", { label: "Outline approval", who: "person", needs: "marks", resetsOn: "new_head" });
        const { view } = mount({ gate: stored, node: null });
        expect(view.container.querySelector(".factory-detail h3")?.textContent).toBe("Outline approval");
        expect(view.container.textContent).toContain("marked by hand");
        expect(view.container.textContent).toContain("clears on a new pull request head");
        expect(view.container.textContent).not.toContain("factory.gate.");
    });

    it("names a gate the app has no words for by the graph's label and shows no rule line", () => {
        const { view } = mount({ gate: gate("sources-checked", { label: "Sources checked" }), node: null });
        expect(view.container.querySelector(".factory-detail h3")?.textContent).toBe("Sources checked");
        expect(view.container.querySelector(".factory-detail p")).toBeNull();
    });

    it("says nothing about tasks for any built-in gate", () => {
        const ids = ["spec-approval", "checks", "review", "merge-queue", "look-check", "operator-word"];
        for (const id of ids) {
            const { view } = mount({ gate: gate(id), node: null });
            expect(view.container.querySelector(".factory-detail h3")?.textContent).not.toBe(id);
            expect(view.container.textContent).not.toMatch(/Kanban|oldest|tokens|on hold|#\d/i);
            cleanup();
        }
        const stored = mount({ gate: gate("linked", { label: "Linked", who: "computed", needs: "computed" }), node: null });
        expect(stored.view.container.textContent).not.toMatch(TASK_WORDS);
    });
});

describe("the stage detail panel", () => {
    it("shows the stage's name, and the way into its Drone only where it has one", () => {
        const plain = mount({ gate: null, node: node() });
        expect(plain.view.container.querySelector(".factory-detail")?.textContent).toBe("Waiting");
        expect(plain.view.container.querySelector("button")).toBeNull();
        cleanup();
        const onOpenDrone = vi.fn();
        const driven = mount({ gate: null, node: node("drone-triager"), onOpenDrone });
        fireEvent.click(driven.view.getByText("Open Drone"));
        expect(onOpenDrone).toHaveBeenCalledWith("drone-triager");
    });
});

describe("the graph canvas (fallback layout, before the worker answers)", () => {
    const fnode = (id: string, name: string): FactoryNode =>
        ({ id, sources: [id], stage: { id, name }, drone: null }) as unknown as FactoryNode;

    it("places stage and gate tiles in flow order with drawn edges between consecutive tiles", () => {
        const view = createRoot(() =>
            render(() => (
                <FactoryGraph
                    chain={[fnode("a", "Alpha"), fnode("b", "Beta")]}
                    gates={[gate("g1", { afterNodeId: "a", label: "First check" })]}
                    needs={null}
                    narrow={false}
                    zoom={1}
                    blockId="board-1"
                    selected={null}
                    onPickNode={() => undefined}
                    onPickGate={() => undefined}
                />
            )),
        );
        const tiles = [...view.container.querySelectorAll(".factory-graph__tile")];
        expect(tiles).toHaveLength(3);
        // No measured width in jsdom: the fallback stacks one column at the engine's margin and pitch.
        expect(tiles[0].getAttribute("style")).toContain("left: 12px");
        expect(tiles[0].getAttribute("style")).toContain("top: 12px");
        expect(tiles[1].getAttribute("style")).toContain("top: 92px");
        expect(view.container.querySelector("[data-factory-gate='g1']")).not.toBeNull();
        // A tile is a name, and only a gate is a button.
        expect(tiles.map((tile) => tile.textContent)).toEqual(["Alpha", "◆First check", "Beta"]);
        expect(tiles[0].querySelector("button")).toBeNull();
        const wires = [...view.container.querySelectorAll(".factory-edge")];
        expect(wires).toHaveLength(2);
        expect(wires[0].getAttribute("d")).toMatch(/^M /);
        cleanup();
    });
});

describe("the narrow-width observer", () => {
    function NarrowHarness() {
        const [el, setEl] = createSignal<HTMLDivElement>();
        const [show, setShow] = createSignal(false);
        const [narrow, setNarrow] = createSignal(false);
        useFactoryNarrow(el, setNarrow);
        return (
            <>
                <Show when={show()}>
                    <div data-testid="pane" ref={(d) => setEl(d)} />
                </Show>
                <output>{narrow() ? "narrow" : "wide"}</output>
                <button onClick={() => setShow(true)}>show</button>
            </>
        );
    }

    it("attaches when the container element appears after mount, and follows its width", async () => {
        class FakeResizeObserver {
            static instances: FakeResizeObserver[] = [];
            el: HTMLDivElement | undefined;
            disconnected = false;
            constructor(
                private cb: (entries: Array<{ contentRect: { width: number } }>) => void,
            ) {
                FakeResizeObserver.instances.push(this);
            }
            observe(el: HTMLDivElement) {
                this.el = el;
            }
            disconnect() {
                this.disconnected = true;
            }
            fire(width: number) {
                this.cb([{ contentRect: { width } }]);
            }
        }
        vi.stubGlobal("ResizeObserver", FakeResizeObserver);
        try {
            const view = render(() => <NarrowHarness />);
            // No element yet: nothing to observe, and no observer burning a one-shot read.
            expect(FakeResizeObserver.instances).toHaveLength(0);
            // The pane renders late (tab switch, reopen): the observer must attach now.
            fireEvent.click(view.getByText("show"));
            await Promise.resolve();
            expect(FakeResizeObserver.instances).toHaveLength(1);
            const observer = FakeResizeObserver.instances[0];
            expect(observer.el).toBe(view.getByTestId("pane"));
            observer.fire(600);
            expect(view.container.querySelector("output")?.textContent).toBe("narrow");
            observer.fire(900);
            expect(view.container.querySelector("output")?.textContent).toBe("wide");
            cleanup();
            expect(observer.disconnected).toBe(true);
        } finally {
            vi.unstubAllGlobals();
        }
    });
});
