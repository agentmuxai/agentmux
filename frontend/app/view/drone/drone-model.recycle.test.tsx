// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The idle window reload waits for a drone that has unsaved edits: they are only in the page. */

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

import { recycleBlockers } from "@/app/store/recycle-blockers";
import { onUnsavedHeldChanged, unsavedHeldCount } from "@/app/view/editor/editor-unsaved";
import { createSignal } from "solid-js";
import { DroneViewModel } from "./drone-model";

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
    model.dispose();
    handlers.clear();
    vi.clearAllMocks();
});

const WHY = "a drone has unsaved changes";

describe("a drone being edited and the idle reload", () => {
    it("holds nothing back while the open drone is as srv has it", () => {
        expect(recycleBlockers()).not.toContain(WHY);
    });

    it("holds the reload back after an edit, until the pane is gone", () => {
        model.setName("Mine, edited");
        expect(recycleBlockers()).toContain(WHY);
        model.dispose();
        expect(recycleBlockers()).not.toContain(WHY);
    });

    it("holds it for an edit typed before srv has said which save the drone was opened at", async () => {
        rpc.state.mockImplementation(() => new Promise(() => {}));
        void model.openDrone("d1");
        await flush();
        expect(recycleBlockers()).not.toContain(WHY);
        model.setName("Mine, renamed at once");
        expect(recycleBlockers()).toContain(WHY);
    });

    it("holds it for an edit when srv could not say which save the drone was opened at", async () => {
        rpc.state.mockImplementation(async () => {
            throw new Error("busy");
        });
        await model.openDrone("d1");
        await flush();
        model.setName("Mine, renamed");
        expect(recycleBlockers()).toContain(WHY);
    });

    it("counts a new drone once something is put in it, not while it is blank", () => {
        model.newDrone();
        expect(recycleBlockers()).not.toContain(WHY);
        model.setName("Nightly");
        expect(recycleBlockers()).toContain(WHY);
    });
});

describe("what the window is told the open drone holds", () => {
    // The window publishes what it was last told: a count that changes in silence stays wrong on its record.
    let told = 0;
    let stop: () => void;
    beforeEach(() => {
        told = unsavedHeldCount();
        stop = onUnsavedHeldChanged(() => (told = unsavedHeldCount()));
    });
    afterEach(() => stop());

    it("is nothing again once an edit is saved", async () => {
        rpc.upsert.mockImplementation(async (sent: DroneDefinition) => ({ ...sent, updated_at: 2 }));
        model.setName("Mine, edited");
        expect(told).toBe(1);
        await model.save();
        await flush();
        expect(told).toBe(0);
    });

    it("is nothing for a new drone that starts from a template", () => {
        model.newDrone(() => model.setName("From a template"));
        expect(told).toBe(0);
    });

    it("is the drone while something is typed only in its open trigger form", () => {
        const [edited, setEdited] = createSignal(false);
        const closeForm = model.watchTriggerForm({ edited, commit: () => true });
        setEdited(true);
        expect(told).toBe(1);
        closeForm();
        expect(told).toBe(0);
    });
});
