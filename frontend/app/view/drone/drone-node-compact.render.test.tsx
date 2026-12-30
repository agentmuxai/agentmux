// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A selected node's rows are compact Fields: a text box shows its heading as ghost text and keeps the heading as its
 * accessible name, the example is the explanation (an instant hover, with an info mark for a finger), and a select keeps
 * its heading beside it. Real DroneViewModel and DroneView; only RPC is mocked.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        ListBundlesCommand: () => Promise.resolve([]),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { dispatch as dispatchRun } from "@/app/store/drone-run-state-store";
import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";

let model: DroneViewModel | null = null;

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

afterEach(() => {
    cleanup();
    model?.dispose();
    model = null;
});

function mountSelected(kind: Parameters<DroneViewModel["addNode"]>[0]) {
    model = new DroneViewModel({ blockId: "drone-test-block", meta: () => ({ "drone:section": "drones" }) } as any);
    model.showCanvas();
    const node = model.addNode(kind, { x: 0, y: 0 });
    model.setSelected(node.id);
    return render(() => <DroneView model={model!} />);
}

describe("a node's rows", () => {
    it("show a text box's heading as its ghost text and keep it as the box's name", () => {
        const view = mountSelected("task");
        const title = view.getByLabelText("Title") as HTMLInputElement;
        expect(title.placeholder).toBe("Title");
        expect(title.closest(".ui-field--compact")?.classList.contains("nodrag")).toBe(true);
    });

    it("offer the board between who it is for and the key, writing it to the node as typed", () => {
        const view = mountSelected("task");
        const board = view.getByLabelText("Board") as HTMLInputElement;
        expect(board.placeholder).toBe("Board");
        const row = board.closest(".ui-field--compact")!;
        expect(row.querySelector(".ui-field-description--sr")?.textContent).toBe("the board the task is filed on, by name or slug; empty is the default board");
        // Between For and Key in the inspector's reading order.
        const key = view.getByLabelText("Key");
        expect(board.compareDocumentPosition(key) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
        fireEvent.input(board, { target: { value: "work" } });
        expect(model!.draftAtom().graph.nodes[0].data["board"]).toBe("work");
    });

    it("put the example in the explanation, with an info mark, not in the box", () => {
        const view = mountSelected("task");
        const key = view.getByLabelText("Key") as HTMLInputElement;
        expect(key.placeholder).toBe("Key");
        const row = key.closest(".ui-field--compact")!;
        expect(row.querySelector(".ui-field-description--sr")?.textContent).toBe("one task per key, e.g. {{a.workflow}}");
        expect(row.querySelector("button.ui-field-info")).not.toBeNull();
    });

    it("keep a select's heading beside it", () => {
        const view = mountSelected("api");
        const method = view.getByLabelText("Method");
        expect(method.tagName).toBe("SELECT");
        expect(method.closest(".ui-field--compact")?.classList.contains("ui-field--ghosted")).toBe(false);
    });
});

describe("a node's label", () => {
    it("is edited in the selected node and shown in its header in place of the kind's name", () => {
        const view = mountSelected("task");
        const header = () => view.container.querySelector(".drone-node-label")?.textContent?.trim();
        expect(header()).toBe("Task");
        const label = view.getByLabelText("Label") as HTMLInputElement;
        fireEvent.input(label, { target: { value: "File the follow-up" } });
        expect(header()).toBe("File the follow-up");
        expect(model!.draftAtom().graph.nodes[0].data["label"]).toBe("File the follow-up");
        // Emptied, it goes away and the header names the kind again.
        fireEvent.input(label, { target: { value: "  " } });
        expect(header()).toBe("Task");
        expect(model!.draftAtom().graph.nodes[0].data["label"]).toBeUndefined();
    });

    it("keeps the full label in the hover tip when the fixed tile ellipsises it", () => {
        const view = mountSelected("task");
        const long = "A very long label that cannot fit on one line inside the fixed drone tile";
        const label = view.getByLabelText("Label") as HTMLInputElement;
        fireEvent.input(label, { target: { value: long } });
        const span = view.container.querySelector(".drone-node-label")!;
        expect(span.textContent?.trim()).toBe(long);
        expect(span.getAttribute("data-hover-tip")).toBe(`${long} · Task`);
        expect(span.getAttribute("aria-description")).toBe(`${long} · Task`);
        expect(label.value).toBe(long);
    });
});

describe("a node's run status", () => {
    function mountNode() {
        model = new DroneViewModel({ blockId: "drone-test-block", meta: () => ({ "drone:section": "drones" }) } as any);
        model.showCanvas();
        const node = model.addNode("task", { x: 0, y: 0 });
        const view = render(() => <DroneView model={model!} />);
        return { view, node };
    }

    it("draws nothing while the drone is idle, then the block's status as its run moves", async () => {
        const { view, node } = mountNode();
        const badge = () => view.container.querySelector(".drone-node-status");
        expect(badge()).toBeNull();

        dispatchRun("drone-test-block", { type: "RunStarted", runId: "r1", droneId: "test" });
        dispatchRun("drone-test-block", { type: "BlockStarted", blockId: node.id });
        expect(await view.findByText("Running")).toBeTruthy();
        expect(badge()?.getAttribute("data-node-status")).toBe("running");

        dispatchRun("drone-test-block", { type: "BlockWaiting", blockId: node.id, waitingOnPerson: true });
        expect(await view.findByText("Waiting for you")).toBeTruthy();
        expect(badge()?.getAttribute("data-node-status")).toBe("waiting-on-person");

        dispatchRun("drone-test-block", { type: "BlockDone", blockId: node.id, output: "ok" });
        expect(await view.findByText("Done")).toBeTruthy();
        expect(badge()?.getAttribute("data-node-status")).toBe("done");
    });
});
