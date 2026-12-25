// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The notice under the Drone bar when someone else saved the open drone: it says who, and offers the choice only when there are unsaved edits. */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { DroneDefinition } from "@/types/rpc/DroneDefinition";

const rpc = vi.hoisted(() => ({ state: vi.fn(), get: vi.fn(), upsert: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneCardsCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        GetDronePayloadSchemaCommand: () => Promise.resolve(null),
        ListBundlesCommand: () => Promise.resolve([]),
        JobsTemplatesListCommand: () => Promise.resolve({ templates: [] }),
        GetDroneStateCommand: () => rpc.state(),
        GetDroneCommand: () => rpc.get(),
        UpsertDroneCommand: (_client: unknown, sent: unknown) => rpc.upsert(sent),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// Several parts of the pane listen for the same event: every listener hears it.
const listeners = new Set<() => void>();
const handlers = { get: (_event: string) => () => [...listeners].forEach((l) => l()), clear: () => listeners.clear() };
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, handler: () => void) => {
        if (event === "drones:changed") listeners.add(handler);
        return () => listeners.delete(handler);
    },
}));

import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

const drone = (name: string): DroneDefinition => ({
    id: "d1",
    name,
    description: "",
    graph: { nodes: [{ id: "n0", position: { x: 0, y: 0 }, data: { kind: "variables" } }], edges: [] },
    viewport: { x: 0, y: 0, zoom: 1 },
    created_at: 1,
    updated_at: 1,
});

let model: DroneViewModel;
let revision = "r1";
let current = drone("Mine");
const flush = async () => {
    for (let i = 0; i < 12; i++) await Promise.resolve();
};
const button = (root: HTMLElement, label: string) => [...root.querySelectorAll("button")].find((b) => b.textContent?.trim() === label);

beforeEach(async () => {
    revision = "r1";
    current = drone("Mine");
    rpc.state.mockImplementation(async () => ({ revision, saved_by: "agent:opaz", saved_at: 1 }));
    rpc.get.mockImplementation(async () => current);
    model = new DroneViewModel({ blockId: "drone-changed-render-block", meta: () => ({ "drone:section": "drones" }) } as any);
    await flush();
    await model.openDrone("d1");
    await flush();
});

afterEach(() => {
    cleanup();
    model.dispose();
    handlers.clear();
    vi.clearAllMocks();
});

describe("the notice that someone else saved the open drone", () => {
    it("says who, with no choice, when the pane had nothing unsaved", async () => {
        const { container } = render(() => <DroneView model={model} />);
        revision = "r2";
        current = drone("Mine, changed");
        handlers.get("drones:changed")!();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')?.textContent).toContain("opaz changed this drone"));
        expect(button(container, "Use theirs")).toBeUndefined();
        fireEvent.click(button(container, "OK")!);
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')).toBeNull());
    });

    it("offers theirs or mine when there are unsaved edits, and keeps the edits until one is chosen", async () => {
        const { container } = render(() => <DroneView model={model} />);
        model.setName("Mine, renamed");
        revision = "r2";
        current = drone("Theirs");
        handlers.get("drones:changed")!();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')?.textContent).toContain("while you were editing"));
        expect(model.draftAtom().name).toBe("Mine, renamed");
        fireEvent.click(button(container, "Use theirs")!);
        await waitFor(() => expect(model.draftAtom().name).toBe("Theirs"));
        expect(container.querySelector('[data-testid="drone-changed"]')).toBeNull();
    });

    it("keeps an open trigger form that was typed in, and asks", async () => {
        const { container } = render(() => <DroneView model={model} />);
        fireEvent.click(button(container, "Add trigger")!);
        const name = () => container.querySelector<HTMLInputElement>(".drone-when-editor input");
        fireEvent.input(name()!, { target: { value: "Mondays" } });
        revision = "r2";
        current = drone("Theirs");
        handlers.get("drones:changed")!();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')?.textContent).toContain("while you were editing"));
        expect(name()?.value).toBe("Mondays");
        expect(model.draftAtom().name).toBe("Mine");
    });

    it("reloads over a trigger form nothing was typed in, as before", async () => {
        const { container } = render(() => <DroneView model={model} />);
        fireEvent.click(button(container, "Add trigger")!);
        revision = "r2";
        current = drone("Theirs");
        handlers.get("drones:changed")!();
        await waitFor(() => expect(model.draftAtom().name).toBe("Theirs"));
        expect(container.querySelector(".drone-when-editor")).toBeNull();
    });

    it("shows the choice when srv refuses a save over a newer version, and Keep mine saves over it", async () => {
        const { container } = render(() => <DroneView model={model} />);
        model.setName("Mine, renamed");
        // Saved by an agent with no event reaching this pane.
        revision = "r2";
        current = { ...drone("Theirs"), updated_at: 2 };
        rpc.upsert.mockRejectedValueOnce(new Error("upsertdrone: drone-changed: saved since it was read"));
        expect(await model.save()).toBeNull();
        await waitFor(() => expect(button(container, "Keep mine")).toBeTruthy());
        expect(model.draftAtom().name).toBe("Mine, renamed");
        rpc.upsert.mockImplementationOnce(async (sent: DroneDefinition) => sent);
        fireEvent.click(button(container, "Keep mine")!);
        await model.save();
        expect(rpc.upsert).toHaveBeenLastCalledWith(expect.objectContaining({ name: "Mine, renamed", updated_at: 2 }));
    });

    it("saves again, unasked, when only the save time moved", async () => {
        current = { ...drone("Mine"), updated_at: 2 };
        model.setName("Mine, renamed");
        rpc.upsert.mockRejectedValueOnce(new Error("upsertdrone: drone-changed: saved since it was read"));
        rpc.upsert.mockImplementationOnce(async (sent: DroneDefinition) => sent);
        expect(await model.save()).toBe("d1");
        expect(rpc.upsert).toHaveBeenLastCalledWith(expect.objectContaining({ updated_at: 2 }));
    });

    it("does not save over an edit that lands between reading the revision and reading the drone", async () => {
        const { container } = render(() => <DroneView model={model} />);
        model.setName("Mine, renamed");
        // The revision is read before the edit, the definition after it.
        current = { ...drone("Theirs"), updated_at: 2 };
        rpc.upsert.mockRejectedValueOnce(new Error("upsertdrone: drone-changed: saved since it was read"));
        expect(await model.save()).toBeNull();
        expect(rpc.upsert).toHaveBeenCalledOnce();
        await waitFor(() => expect(button(container, "Keep mine")).toBeTruthy());
        expect(model.draftAtom().name).toBe("Mine, renamed");
    });

    it("says a deleted drone was deleted, and saves it as a new one only when asked", async () => {
        const { container } = render(() => <DroneView model={model} />);
        rpc.upsert.mockRejectedValueOnce(new Error("upsertdrone: drone-deleted: it is not there any more"));
        await model.run();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-changed"]')?.textContent).toContain("deleted"));
        expect(rpc.upsert).toHaveBeenCalledOnce();
        // A copy: what is sent is the live draft, which the answer then changes.
        let sent: DroneDefinition | undefined;
        rpc.upsert.mockImplementationOnce(async (draft: DroneDefinition) => {
            sent = JSON.parse(JSON.stringify(draft));
            return { ...sent!, id: "d2", updated_at: 5 };
        });
        fireEvent.click(button(container, "Save as a new drone")!);
        await waitFor(() => expect(model.draftAtom().id).toBe("d2"));
        expect(sent).toMatchObject({ id: "", updated_at: 0, created_at: 0 });
    });
});

describe("leaving a drone with unsaved edits", () => {
    const panel = (root: HTMLElement) => root.querySelector('[data-testid="drone-leave"]');

    beforeEach(() => {
        rpc.upsert.mockImplementation(async (sent: DroneDefinition) => ({ ...sent, id: "d1" }));
    });

    it("asks at Back, and keeps the edits when the person stays", async () => {
        const { container } = render(() => <DroneView model={model} />);
        model.setName("Mine, renamed");
        model.showCards();
        expect(model.screenAtom()).toBe("canvas");
        expect(panel(container)?.textContent).toContain("unsaved changes");
        fireEvent.click(button(container, "Keep editing")!);
        await flush();
        expect(panel(container)).toBeNull();
        expect(model.screenAtom()).toBe("canvas");
        expect(model.draftAtom().name).toBe("Mine, renamed");
    });

    it("leaves once the edits are discarded, and saves them first when asked to", async () => {
        const { container } = render(() => <DroneView model={model} />);
        model.setName("Dropped");
        model.showCards();
        fireEvent.click(button(container, "Discard changes")!);
        await waitFor(() => expect(model.screenAtom()).toBe("cards"));
        expect(rpc.upsert).not.toHaveBeenCalled();
        await model.openDrone("d1");
        await flush();
        expect(model.draftAtom().name).toBe("Mine");
        model.setName("Kept");
        model.showCards();
        fireEvent.click(button(panel(container) as HTMLElement, "Save")!);
        await waitFor(() => expect(model.screenAtom()).toBe("cards"));
        expect(rpc.upsert.mock.calls[0][0].name).toBe("Kept");
    });

    it("shows the drone asked for when it is the one being edited, edits and all", async () => {
        model.setName("Mine, renamed");
        model.showCards();
        expect(await model.openDrone("d1")).toBe(true);
        expect(model.draftAtom().name).toBe("Mine, renamed");
        expect(model.leavingAtom()).toBe(false);
    });

    it("asks before another drone or a new one takes the draft's place, a never-saved one too", async () => {
        model.setName("Mine, renamed");
        const other = model.openDrone("d2");
        expect(model.leavingAtom()).toBe(true);
        await model.answerLeave("stay");
        expect(await other).toBe(false);
        model.newDrone();
        expect(model.draftAtom().name).toBe("Mine, renamed");
        await model.answerLeave("discard");
        await flush();
        expect(model.draftAtom().id).toBe("");
        model.setName("Never saved");
        model.showCards();
        expect(model.leavingAtom()).toBe(true);
        expect(model.screenAtom()).toBe("canvas");
    });

    it("asks again after a discard when the other drone could not be read", async () => {
        model.setName("Mine, renamed");
        const other = model.openDrone("d2");
        rpc.get.mockRejectedValueOnce(new Error("gone"));
        await model.answerLeave("discard");
        expect(await other).toBe(false);
        expect(model.draftAtom().name).toBe("Mine, renamed");
        model.showCards();
        expect(model.leavingAtom()).toBe(true);
    });

    it("drops the question once the drone is saved from the bar", async () => {
        const { container } = render(() => <DroneView model={model} />);
        model.setName("Mine, renamed");
        model.showCards();
        expect(panel(container)).not.toBeNull();
        await model.save();
        await flush();
        expect(panel(container)).toBeNull();
        expect(model.screenAtom()).toBe("canvas");
    });

    it("does not ask about a new drone nobody has typed in", async () => {
        model.newDrone(() => model.addNode("agent", { x: 80, y: 80 }));
        model.showCards();
        expect(model.leavingAtom()).toBe(false);
        expect(model.screenAtom()).toBe("cards");
    });

    it("saves what is typed in the open trigger form, and adds nothing for an untouched one", async () => {
        const { container } = render(() => <DroneView model={model} />);
        fireEvent.click(button(container, "Add trigger")!);
        await model.save();
        expect(rpc.upsert.mock.calls[0][0].triggers ?? []).toEqual([]);
        await flush();
        const add = button(container, "Add trigger")!;
        if (!add.disabled) fireEvent.click(add);
        const name = container.querySelector<HTMLInputElement>(".drone-when-editor input")!;
        fireEvent.input(name, { target: { value: "Mornings" } });
        await model.save();
        expect(rpc.upsert.mock.calls[1][0].triggers.map((t: { name: string }) => t.name)).toEqual(["Mornings"]);
    });
});
