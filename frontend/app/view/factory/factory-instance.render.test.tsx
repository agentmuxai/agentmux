// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Factory detail panel: switching the selected gate re-derives its words (the Show keeps its
 * children across gate-to-gate changes), the gate's button names the stage it actually opens, and a
 * multi-source stage's median is labelled approximate.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createRoot, createSignal, Show } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { FactoryDetail, FactoryGraph, useFactoryNarrow } from "./factory-instance";
import type { FactoryGate, FactoryNode } from "./factory-graph";

afterEach(() => cleanup());

function gate(id: string, count: number | null, stored: Partial<FactoryGate> = {}): FactoryGate {
    return { id, afterNodeId: "specd", count, tracked: count !== null, marked: false, failing: 0, recent: [], label: null, who: "", needs: "", resetsOn: "", ...stored };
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

describe("a marked gate's detail", () => {
    const marked = (recent: FactoryGate["recent"], failing = 0): FactoryGate => ({
        id: "operator-word",
        afterNodeId: "merged",
        count: 2,
        tracked: true,
        marked: true,
        failing,
        recent,
        label: null,
        who: "",
        needs: "",
        resetsOn: "",
    });

    it("lists who marked what and how long ago, and the person's words only as the quote the machine heard", () => {
        const { view } = mount({
            gate: marked([
                { task: "#12", state: "passed", effect: "passed", by: "agent-a", at: 0, quote: { person: "the-person", text: "go ahead", at: 1 } },
            ]),
            node: null,
        });
        const text = view.container.textContent ?? "";
        expect(text).toContain("Recent marks");
        expect(text).toContain("#12");
        expect(text).toContain("agent-a");
        expect(view.container.querySelector(".factory-mark__quote")?.textContent).toContain("go ahead");
        expect(view.container.querySelector(".factory-mark--passed")).not.toBeNull();
    });

    it("draws a mark that does not count outlined and says why, and shows no quote it was never given", () => {
        const { view } = mount({
            gate: marked([{ task: "#7", state: "passed", effect: "passed_unattested", by: "agent-b", at: 0 }]),
            node: null,
        });
        expect(view.container.querySelector(".factory-mark--passed_unattested")).not.toBeNull();
        expect(view.container.textContent).toContain("an agent says the person approved; no quote");
        expect(view.container.querySelector(".factory-mark__quote")).toBeNull();
    });

    it("says how many fail, and shows no marks section for a gate nobody marked", () => {
        const failing = mount({ gate: marked([{ task: "#3", state: "failed", effect: "failed", by: "agent-c", at: 0, note: "clipped" }], 1), node: null });
        expect(failing.view.container.querySelector(".factory-gate__failing")?.textContent).toBe("1 failing");
        expect(failing.view.container.textContent).toContain("clipped");
        cleanup();
        const none = mount({ gate: gate("checks", 2), node: null });
        expect(none.view.container.querySelector(".factory-marks")).toBeNull();
        expect(none.view.container.querySelector(".factory-gate__failing")).toBeNull();
    });

    it("names a gate the app has no words for by the graph's label and shows no rule line", () => {
        const { view } = mount({ gate: { ...marked([]), id: "sources-checked", label: "Sources checked" }, node: null });
        expect(view.container.querySelector(".factory-detail h3")?.textContent).toBe("Sources checked");
    });
});

describe("the graph canvas (fallback layout, before the worker answers)", () => {
    const fnode = (id: string, name: string): FactoryNode =>
        ({ id, sources: [id], stage: { id, name }, count: 2, held: 0, oldestUpdatedAt: null, medianTokens: null, drone: null }) as unknown as FactoryNode;

    it("places stage and gate tiles in flow order with drawn edges between consecutive tiles", () => {
        const view = createRoot(() =>
            render(() => (
                <FactoryGraph
                    chain={[fnode("a", "Alpha"), fnode("b", "Beta")]}
                    gates={[gate("g1", 2, { afterNodeId: "a" })]}
                    needs={null}
                    narrow={false}
                    zoom={1}
                    blockId="board-1"
                    now={0}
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
        expect(tiles[1].getAttribute("style")).toContain("top: 124px");
        expect(view.container.querySelector("[data-factory-gate='g1']")).not.toBeNull();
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
