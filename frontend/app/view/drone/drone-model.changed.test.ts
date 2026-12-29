// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A drone saved by someone else while it is open (docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md §6): a pane with no unsaved
 * edits shows their version and says who saved it; a pane with unsaved edits keeps them and asks; the person's own save is not
 * taken for someone else's. Real model; only RPC and the event bus are mocked.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    state: vi.fn(),
    get: vi.fn(),
    upsert: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneCardsCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        GetDronePayloadSchemaCommand: () => Promise.resolve(null),
        GetDroneStateCommand: () => rpc.state(),
        GetDroneCommand: () => rpc.get(),
        UpsertDroneCommand: (_c: unknown, d: unknown) => rpc.upsert(d),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const handlers = new Map<string, () => void>();
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, handler: () => void) => {
        handlers.set(event, handler);
        return () => handlers.delete(event);
    },
}));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import { DroneViewModel, droneContent } from "./drone-model";

const flush = async () => {
    for (let i = 0; i < 12; i++) await Promise.resolve();
};

const drone = (name: string, nodes = 1): DroneDefinition => ({
    id: "d1",
    name,
    description: "",
    graph: {
        nodes: Array.from({ length: nodes }, (_, i) => ({ id: `n${i}`, position: { x: 0, y: 0 }, data: { kind: "variables" } })),
        edges: [],
    },
    viewport: { x: 0, y: 0, zoom: 1 },
    created_at: 1,
    updated_at: 1,
});

let model: DroneViewModel;
/** What srv holds: the drone, and the revision it says. */
let stored: { def: DroneDefinition; revision: string; by: string };

const saveElsewhere = async (def: DroneDefinition, revision: string, by = "agent:opaz") => {
    stored = { def, revision, by };
    handlers.get("drones:changed")!();
    await flush();
};

beforeEach(async () => {
    stored = { def: drone("Mine"), revision: "r1", by: "operator" };
    rpc.state.mockImplementation(async () => ({ revision: stored.revision, saved_by: stored.by, saved_at: 1 }));
    rpc.get.mockImplementation(async () => stored.def);
    rpc.upsert.mockImplementation(async (d: DroneDefinition) => {
        stored = { def: d, revision: "r-mine", by: "operator" };
        return d;
    });
    model = new DroneViewModel({ blockId: "drone-changed-block", meta: () => ({}) } as unknown as PaneTabHostContext);
    await flush();
    await model.openDrone("d1");
    await flush();
});

afterEach(() => {
    model.dispose();
    handlers.clear();
    vi.clearAllMocks();
});

describe("a drone saved by someone else while it is open", () => {
    it("is reloaded in a pane with no unsaved edits, and says who saved it", async () => {
        await saveElsewhere(drone("Mine", 3), "r2");
        expect(model.draftAtom().graph.nodes).toHaveLength(3);
        expect(model.changedAtom()).toMatchObject({ by: "opaz", reloaded: true });
    });

    it("is not reloaded over unsaved edits: the pane keeps them and asks", async () => {
        model.setName("Mine, renamed");
        await saveElsewhere(drone("Mine", 3), "r2");
        expect(model.draftAtom().name).toBe("Mine, renamed");
        expect(model.draftAtom().graph.nodes).toHaveLength(1);
        expect(model.changedAtom()).toMatchObject({ by: "opaz", reloaded: false });

        model.reloadChanged();
        expect(model.draftAtom().name).toBe("Mine");
        expect(model.draftAtom().graph.nodes).toHaveLength(3);
        expect(model.changedAtom()).toBeNull();
    });

    it("keeps the person's edits when they say so, and the next save overwrites on purpose", async () => {
        model.setName("Mine, renamed");
        await saveElsewhere(drone("Theirs", 3), "r2");
        model.keepMine();
        expect(model.changedAtom()).toBeNull();
        expect(model.draftAtom().name).toBe("Mine, renamed");
        // Asking again about the same revision says nothing more.
        handlers.get("drones:changed")!();
        await flush();
        expect(model.changedAtom()).toBeNull();
        await model.save();
        expect(rpc.upsert).toHaveBeenCalledWith(expect.objectContaining({ name: "Mine, renamed" }));
    });

    it("is not mistaken for the person's own save", async () => {
        model.setName("Mine, renamed");
        await model.save();
        handlers.get("drones:changed")!();
        await flush();
        expect(model.changedAtom()).toBeNull();
        expect(model.draftAtom().name).toBe("Mine, renamed");
    });

    it("says nothing about a drone that was not changed", async () => {
        handlers.get("drones:changed")!();
        await flush();
        expect(model.changedAtom()).toBeNull();
    });

    it("does not pair old content with a newer revision when an agent saves while the pane opens", async () => {
        model.dispose();
        stored = { def: drone("Mine"), revision: "r1", by: "operator" };
        rpc.state.mockImplementation(async () => ({ revision: stored.revision, saved_by: stored.by, saved_at: 1 }));
        rpc.get.mockImplementationOnce(async () => {
            const old = stored.def;
            // The agent's save lands after this read and before the pane finishes marking its base.
            stored = { def: { ...drone("Theirs", 3), updated_at: 2 }, revision: "r2", by: "agent:opaz" };
            return old;
        });
        rpc.upsert.mockImplementation(async (d: DroneDefinition) => {
            if (d.updated_at !== stored.def.updated_at) throw new Error("upsertdrone: drone-changed: saved since it was read");
            stored = { def: d, revision: "r-mine", by: "operator" };
            return d;
        });
        model = new DroneViewModel({ blockId: "drone-changed-block", meta: () => ({}) } as unknown as PaneTabHostContext);
        await model.openDrone("d1");
        await flush();
        model.setName("Mine, renamed");
        expect(await model.save()).toBeNull();
        expect(stored.def.name).toBe("Theirs");
        expect(model.draftAtom().name).toBe("Mine, renamed");
        expect(model.changedAtom()).toMatchObject({ by: "opaz", reloaded: false });
    });

    it("leaves the answer about unsaved edits as it was when an agent re-saves the drone unchanged", async () => {
        await saveElsewhere({ ...drone("Mine"), updated_at: 2 }, "r2");
        model.showCards();
        expect(model.leavingAtom()).toBe(false);
        await model.openDrone("d1");
        model.setName("Mine, renamed");
        await saveElsewhere({ ...drone("Mine"), updated_at: 3 }, "r3");
        expect(model.changedAtom()).toBeNull();
        model.showCards();
        expect(model.leavingAtom()).toBe(true);
    });

    it("has nothing unsaved after showing an agent's change in a pane with no edits", async () => {
        await saveElsewhere(drone("Theirs", 3), "r2");
        model.showCards();
        expect(model.leavingAtom()).toBe(false);
        expect(model.screenAtom()).toBe("cards");
    });

    it("still has unsaved edits under an agent's change, until theirs is taken", async () => {
        model.setName("Mine, renamed");
        await saveElsewhere(drone("Theirs", 3), "r2");
        model.keepMine();
        model.showCards();
        expect(model.leavingAtom()).toBe(true);
        await model.answerLeave("stay");
        await saveElsewhere(drone("Theirs again", 2), "r3");
        model.reloadChanged();
        model.showCards();
        expect(model.leavingAtom()).toBe(false);
    });

    it("saves again, unasked, when an agent re-saved the same trigger", async () => {
        model.dispose();
        const trigger = {
            id: "t1",
            kind: "cron",
            owner: "operator",
            created_by: "operator",
            created_by_uid: "",
            last_written_by: "operator",
        } as never;
        stored = { def: { ...drone("Mine"), triggers: [trigger] }, revision: "r1", by: "operator" };
        rpc.state.mockImplementation(async () => ({ revision: stored.revision, saved_by: stored.by, saved_at: 1 }));
        rpc.get.mockImplementation(async () => stored.def);
        rpc.upsert.mockRejectedValueOnce(new Error("upsertdrone: drone-changed: saved since it was read"));
        rpc.upsert.mockImplementation(async (d: DroneDefinition) => {
            stored = { def: d, revision: "r-mine", by: "operator" };
            return d;
        });
        model = new DroneViewModel({ blockId: "drone-changed-block", meta: () => ({}) } as unknown as PaneTabHostContext);
        await model.openDrone("d1");
        await flush();
        model.setName("Mine, renamed");
        // An agent sent the same trigger again: new updated_at and last_written_by, same author-written definition.
        stored = {
            def: {
                ...stored.def,
                updated_at: 2,
                triggers: [{ ...(stored.def.triggers![0] as unknown as Record<string, unknown>), last_written_by: "agent:opaz" }] as never,
            },
            revision: "r2",
            by: "agent:opaz",
        };
        expect(await model.save()).toBe("d1");
        expect(rpc.upsert).toHaveBeenLastCalledWith(expect.objectContaining({ name: "Mine, renamed", updated_at: 2 }));
        expect(model.changedAtom()).toBeNull();
    });
});

describe("what counts as an edit", () => {
    it("is the same for two copies of one drone however their keys are ordered or what the canvas keeps on a node", () => {
        const a = drone("Same", 2);
        const b = JSON.parse(JSON.stringify(a)) as DroneDefinition & { graph: { nodes: Record<string, unknown>[] } };
        // srv writes a node's keys in another order; the canvas adds what it keeps for itself; an empty optional is absent in one.
        b.graph.nodes = b.graph.nodes.map((n) => ({ type: "", selected: true, measured: { width: 10 }, position: n.position, id: n.id, data: n.data })) as never;
        b.viewport = { x: 50, y: 50, zoom: 2 };
        expect(droneContent(b)).toBe(droneContent(a));
    });

    it("is the same whoever owns or last wrote a trigger, as srv's revision has it", () => {
        const withTrigger = (who: string) =>
            ({ ...drone("Mine"), triggers: [{ id: "t1", kind: "cron", owner: who, created_by: who, created_by_uid: who, last_written_by: who }] }) as unknown as DroneDefinition;
        expect(droneContent(withTrigger("agent:opaz"))).toBe(droneContent(withTrigger("operator")));
    });

    it("moves with a name, a node's place or its fields, and with a node added", () => {
        const base = droneContent(drone("Same", 2));
        const moved = drone("Same", 2);
        moved.graph.nodes[0].position = { x: 5, y: 0 };
        const edited = drone("Same", 2);
        (edited.graph.nodes[1].data as Record<string, unknown>).entries = [];
        for (const changed of [drone("Other", 2), moved, edited, drone("Same", 3)]) expect(droneContent(changed)).not.toBe(base);
    });
});
