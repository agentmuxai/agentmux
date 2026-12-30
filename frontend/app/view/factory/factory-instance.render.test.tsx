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

describe("the open factory's chart", () => {
    const fnode = (id: string, name: string, drone: string | null = null): FactoryNode =>
        ({ id, sources: [id], stage: { id, name }, drone }) as unknown as FactoryNode;

    const chart = (props: { chain: FactoryNode[]; gates: FactoryGate[]; needs?: FactoryNode | null; onPickNode?: (id: string) => void; onPickGate?: (id: string) => void; selected?: string }) =>
        render(() => (
            <FactoryGraph
                chain={props.chain}
                gates={props.gates}
                needs={props.needs ?? null}
                selected={props.selected ? { kind: "gate", id: props.selected } : null}
                onPickNode={props.onPickNode ?? (() => undefined)}
                onPickGate={props.onPickGate ?? (() => undefined)}
            />
        ));

    const lines = (root: HTMLElement) => [...root.querySelectorAll(".factory-flow__step")].map((step) => step.textContent);

    it("is the template view's straight line: stages in order, each stop saying whether it is for you or a check", () => {
        const onPickGate = vi.fn();
        const view = chart({
            chain: [fnode("specd", "Spec approved"), fnode("progress", "Building"), fnode("review", "Review")],
            gates: [gate("spec-approval"), gate("review", { afterNodeId: "progress" }), gate("operator-word", { afterNodeId: "review", label: "Release word", who: "person" })],
            needs: fnode("needs", "Needs a person"),
            onPickGate,
        });
        expect(lines(view.container)).toEqual([
            "Spec approved",
            "Stops for you: Spec approval",
            "Building",
            "Check: Review",
            "Review",
            "Stops for you: Release word",
        ]);
        expect(view.container.querySelector("svg")).toBeNull();
        expect(view.container.querySelector(".factory-flow__aside")?.textContent).toContain("Needs a person");
        // A stage is its name, and only a gate is a button.
        expect([...view.container.querySelectorAll("button")].map((b) => b.getAttribute("data-factory-gate"))).toEqual(["spec-approval", "review", "operator-word"]);
        fireEvent.click(view.container.querySelector("[data-factory-gate='review']")!);
        expect(onPickGate).toHaveBeenCalledWith("review");
    });

    it("picks a stop for you when it is pressed, and keeps it marked as a stop while it shows as selected", () => {
        const onPickGate = vi.fn();
        const view = chart({ chain: [fnode("specd", "Spec approved")], gates: [gate("spec-approval")], selected: "spec-approval", onPickGate });
        const stop = view.container.querySelector<HTMLButtonElement>("button[data-factory-gate='spec-approval']")!;
        fireEvent.click(stop);
        expect(onPickGate).toHaveBeenCalledWith("spec-approval");
        expect(stop.getAttribute("aria-pressed")).toBe("true");
        expect(stop.closest(".factory-flow__step")?.classList.contains("factory-flow__step--person")).toBe(true);
    });

    it("makes a stage that a Drone runs a button, in the line and beside it", () => {
        const onPickNode = vi.fn();
        const view = chart({ chain: [fnode("a", "Alpha", "d1")], gates: [], needs: fnode("needs", "Needs me", "d2"), onPickNode });
        for (const id of ["a", "needs"]) fireEvent.click(view.container.querySelector(`button[data-factory-node='${id}']`)!);
        expect(onPickNode.mock.calls).toEqual([["a"], ["needs"]]);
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

describe("a step pressed in a narrow pane", () => {
    it.each(["checks", "spec-approval"])("is scrolled clear of the rule when pressed or reached by keyboard (%s)", (id) => {
        const scrolled = vi.fn();
        Element.prototype.scrollIntoView = scrolled;
        const view = render(() => (
            <div class="factory--narrow">
                <FactoryGraph chain={[node()]} gates={[gate(id, { afterNodeId: "waiting" })]} needs={null} selected={null} onPickNode={() => undefined} onPickGate={() => undefined} />
                <aside class="factory-detail" />
            </div>
        ));
        const step = view.container.querySelector<HTMLButtonElement>("[data-factory-gate]")!;
        fireEvent.click(step);
        expect(scrolled).toHaveBeenCalledTimes(1);
        // A mouse press's focus is left alone: moving the step before the release would lose the click.
        const visible = vi.spyOn(step, "matches").mockReturnValue(false);
        step.focus();
        expect(scrolled).toHaveBeenCalledTimes(1);
        step.blur();
        visible.mockReturnValue(true);
        step.focus();
        expect(scrolled).toHaveBeenCalledTimes(2);
        expect(step.style.scrollMarginBottom).toBe("4px");
        delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
    });
});
