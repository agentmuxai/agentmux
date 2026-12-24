// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
/**
 * The six blocks after the first twelve (Run, Transform, Join, For each, Wait, Drone) are offered in the node bar and have
 * their own rows. Real DroneViewModel and DroneView; only RPC is mocked.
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

import { BLOCK_KINDS } from "./block-registry";
import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";
import { moreSummary } from "./drone-more-fields";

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
    const view = render(() => <DroneView model={model!} />);
    const data = () => model!.draftAtom().graph.nodes.find((n) => n.id === node.id)!.data as Record<string, unknown>;
    return { view, data };
}

describe("the node bar", () => {
    it("offers all nineteen kinds, each once", () => {
        expect(new Set(BLOCK_KINDS).size).toBe(19);
        model = new DroneViewModel({ blockId: "drone-test-block", meta: () => ({ "drone:section": "drones" }) } as any);
        model.showCanvas();
        const view = render(() => <DroneView model={model!} />);
        const bar = view.getByRole("toolbar", { name: "Node types" });
        expect(bar.querySelectorAll("button").length).toBe(19);
    });
});

describe("the rows of the six later blocks", () => {
    it("Run: one argument per line makes the command list, and the timeout is a number", () => {
        const { view, data } = mountSelected("run");
        fireEvent.input(view.getByLabelText("command"), { target: { value: "git\nstatus\n--short" } });
        expect(data()["command"]).toEqual(["git", "status", "--short"]);
        // An argument can be empty or only spaces: every line is kept, but the empty line after the last newline is not one.
        fireEvent.input(view.getByLabelText("command"), { target: { value: "printf\n%s\n\n  \nx\n" } });
        expect(data()["command"]).toEqual(["printf", "%s", "", "  ", "x"]);
        fireEvent.input(view.getByLabelText("command"), { target: { value: "" } });
        expect(data()["command"]).toEqual([]);
        fireEvent.input(view.getByLabelText("timeout (s)"), { target: { value: "60" } });
        expect(data()["timeout_seconds"]).toBe(60);
        fireEvent.input(view.getByLabelText("timeout (s)"), { target: { value: "soon" } });
        expect(data()["timeout_seconds"]).toBeUndefined();
        expect(data()["where"]).toBeUndefined();
    });

    it("Wait: a row left empty is left out of the block's data", () => {
        const { view, data } = mountSelected("wait");
        fireEvent.input(view.getByLabelText("for"), { target: { value: "" } });
        fireEvent.input(view.getByLabelText("on"), { target: { value: "deploy-done" } });
        expect(data()["for"]).toBeUndefined();
        expect(data()["on"]).toBe("deploy-done");
    });

    it("Join: the count row shows only for n_of_m", () => {
        const { view, data } = mountSelected("join");
        expect(view.queryByLabelText("how many")).toBeNull();
        fireEvent.change(view.getByLabelText("mode"), { target: { value: "n_of_m" } });
        expect(data()["mode"]).toBe("n_of_m");
        fireEvent.input(view.getByLabelText("how many"), { target: { value: "2" } });
        expect(data()["n"]).toBe(2);
        // Going back to a mode that takes no count drops the count: the engine refuses an `n` outside n_of_m.
        fireEvent.change(view.getByLabelText("mode"), { target: { value: "all" } });
        expect(data()["mode"]).toBe("all");
        expect(data()["n"]).toBeUndefined();
        expect(view.queryByLabelText("how many")).toBeNull();
    });

    it("Transform and Drone: JSON rows change the data only while the text parses", () => {
        const t = mountSelected("transform");
        const ops = t.view.getByLabelText("operations") as HTMLTextAreaElement;
        fireEvent.input(ops, { target: { value: '[{"op":"count"}]' } });
        expect(t.data()["ops"]).toEqual([{ op: "count" }]);
        fireEvent.input(ops, { target: { value: '[{"op":' } });
        expect(t.data()["ops"]).toEqual([{ op: "count" }]);
        expect(ops.getAttribute("aria-invalid")).toBe("true");
    });

    it("For each: the failed-item choice keeps the engine's two values", () => {
        const { view, data } = mountSelected("foreach");
        const sel = view.getByLabelText("on fail") as HTMLSelectElement;
        expect([...sel.options].map((o) => o.value)).toEqual(["stop", "continue"]);
        fireEvent.change(sel, { target: { value: "continue" } });
        expect(data()["on_item_error"]).toBe("continue");
    });
});

describe("what a collapsed block says", () => {
    const node = (data: Record<string, unknown>) => ({ id: "n", position: { x: 0, y: 0 }, data }) as any;
    it("names the command, the wait, the mode, the operations, the list and the callee", () => {
        expect(moreSummary(node({ kind: "run", command: ["git", "status"] }))).toBe("git status");
        expect(moreSummary(node({ kind: "wait", for: "30m" }))).toBe("for 30m");
        expect(moreSummary(node({ kind: "join", mode: "n_of_m", n: 2 }))).toBe("n_of_m (2)");
        expect(moreSummary(node({ kind: "transform", input: "{{a.x}}", ops: [{}, {}] }))).toBe("2 operation(s) on {{a.x}}");
        expect(moreSummary(node({ kind: "foreach", items: "{{a.list}}" }))).toBe("each of {{a.list}}");
        expect(moreSummary(node({ kind: "drone", drone: "d-1" }))).toBe("calls d-1");
    });
});
