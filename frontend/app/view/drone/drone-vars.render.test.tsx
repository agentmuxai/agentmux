// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Variables step's rows: typing in a box keeps the same box, so it keeps the caret. Real model and view. */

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

function mountVariables(entries: Array<{ name: string; value: string }>) {
    model = new DroneViewModel({ blockId: "drone-test-block", meta: () => ({ "drone:section": "drones" }) } as any);
    model.showCanvas();
    const node = model.addNode("variables", { x: 0, y: 0 });
    model.updateNodeData(node.id, { entries });
    model.setSelected(node.id);
    const result = render(() => <DroneView model={model!} />);
    const boxes = () => [...result.container.querySelectorAll<HTMLInputElement>(".drone-vars-row input")];
    const stored = () => model!.draftAtom().graph.nodes.find((n) => n.id === node.id)!.data["entries"];
    return { boxes, stored, result };
}

describe("the Variables step's boxes", () => {
    it.each([0, 1])("box %i stays the same focused element while it is typed in", (which) => {
        const { boxes, stored } = mountVariables([{ name: "", value: "" }]);
        const box = boxes()[which];
        box.focus();
        for (const text of ["r", "re", "repo"]) {
            fireEvent.input(box, { target: { value: text } });
        }
        expect(boxes()[which]).toBe(box);
        expect(document.activeElement).toBe(box);
        expect(stored()).toEqual([which === 0 ? { name: "repo", value: "" } : { name: "", value: "repo" }]);
    });

    it("removes the row whose button was pressed, and the others keep what they say", () => {
        const { boxes, stored, result } = mountVariables([
            { name: "a", value: "1" },
            { name: "b", value: "2" },
        ]);
        fireEvent.click(result.getAllByLabelText("Remove variable")[0]);
        expect(stored()).toEqual([{ name: "b", value: "2" }]);
        expect(boxes().map((b) => b.value)).toEqual(["b", "2"]);
    });
});
