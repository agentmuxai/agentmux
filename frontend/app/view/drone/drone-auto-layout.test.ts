// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Auto/Manual canvas layout (the wrapping-layout order, PR3): a position-less graph opens in
 * Auto with positions derived by the layout worker as view state (the saved draft is untouched,
 * so the content hash cannot churn on a resize); a graph with stored positions opens in Manual
 * as its author left it; "Tidy up" is the one bake of derived positions into the draft.
 * Real model; only RPC, the event bus and the layout worker are mocked.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    state: vi.fn(),
    get: vi.fn(),
    upsert: vi.fn(),
    layout: vi.fn(),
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
const motion = vi.hoisted(() => ({ reduced: false }));
vi.mock("@/app/motion/motion", () => ({
    shouldReduceMotion: () => motion.reduced,
    scaledMs: (ms: number) => ms,
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => undefined }));
vi.mock("./drone-layout-runner", () => ({ layoutGraphInWorker: (input: unknown) => rpc.layout(input) }));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { LayoutGraphInput, LayoutGraphResult } from "./drone-layout";
import { DroneViewModel, defaultLayoutMode, displayedPosition } from "./drone-model";

const flush = async () => {
    for (let i = 0; i < 12; i++) await Promise.resolve();
};

/** The stubbed worker: lay the nodes out in one row of 192px pitches, in model order. */
const rowLayout = (input: LayoutGraphInput, dx = 0): LayoutGraphResult => ({
    positions: Object.fromEntries(input.nodes.map((n, i) => [n.id, { x: dx + i * 192, y: 0 }])),
    bands: Object.fromEntries(input.nodes.map((n) => [n.id, 0])),
    bends: {},
    loopEdgeIds: [],
    width: input.nodes.length * 192,
    height: 76,
});

const droneWith = (positions: Array<{ x: number; y: number }>): DroneDefinition => ({
    id: "d1",
    name: "Mine",
    description: "",
    graph: {
        nodes: positions.map((position, i) => ({ id: `n${i}`, position, data: { kind: "variables" } })),
        edges: positions.slice(1).map((_, i) => ({ id: `e${i}`, source: `n${i}`, target: `n${i + 1}` })),
    },
    viewport: { x: 0, y: 0, zoom: 1 },
    created_at: 1,
    updated_at: 1,
});

let model: DroneViewModel;
let stored: DroneDefinition;

beforeEach(async () => {
    stored = droneWith([{ x: 0, y: 0 }, { x: 0, y: 0 }, { x: 0, y: 0 }]);
    rpc.state.mockImplementation(async () => ({ revision: "r1", saved_by: "operator", saved_at: 1 }));
    rpc.get.mockImplementation(async () => stored);
    rpc.upsert.mockImplementation(async (d: DroneDefinition) => d);
    rpc.layout.mockImplementation(async (input: LayoutGraphInput) => rowLayout(input));
    model = new DroneViewModel({ blockId: "auto-layout-block", meta: () => ({}) } as unknown as PaneTabHostContext);
    await flush();
    await model.openDrone("d1");
    await flush();
});

afterEach(() => {
    model.dispose();
    vi.clearAllMocks();
});

describe("the opening mode", () => {
    it("is pure: no positions of its own opens in Auto, stored positions open in Manual", () => {
        expect(defaultLayoutMode([])).toBe("auto");
        expect(defaultLayoutMode([{ position: { x: 0, y: 0 } }])).toBe("auto");
        expect(defaultLayoutMode([{ position: { x: 0, y: 0 } }, { position: { x: 40, y: 0 } }])).toBe("manual");
    });

    it("opens a position-less graph in Auto and a placed one in Manual, as written", async () => {
        expect(model.layoutModeAtom()).toBe("auto");
        stored = droneWith([{ x: 10, y: 20 }, { x: 300, y: 20 }]);
        await model.openDrone("d1");
        await flush();
        expect(model.layoutModeAtom()).toBe("manual");
        expect(model.draftAtom().graph.nodes.map((n) => ({ ...n.position }))).toEqual([{ x: 10, y: 20 }, { x: 300, y: 20 }]);
    });

    it("samples the drawn position from the mode: derived in Auto, stored in Manual", () => {
        const node = { id: "n0", position: { x: 5, y: 5 } };
        expect(displayedPosition("auto", { n0: { x: 9, y: 9 } }, node)).toEqual({ x: 9, y: 9 });
        expect(displayedPosition("auto", null, node)).toEqual({ x: 5, y: 5 });
        expect(displayedPosition("manual", { n0: { x: 9, y: 9 } }, node)).toEqual({ x: 5, y: 5 });
    });
});

describe("derived positions", () => {
    it("arrive as view state: the draft's stored positions (and so its content) are untouched", async () => {
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        expect(rpc.layout).toHaveBeenCalledTimes(1);
        expect(model.derivedPositionsAtom()).toEqual({ n0: { x: 0, y: 0 }, n1: { x: 192, y: 0 }, n2: { x: 384, y: 0 } });
        // The layout's bends land with its positions (the stub answers {}), as view state.
        expect(model.derivedBendsAtom()).toEqual({});
        expect(model.draftAtom().graph.nodes.map((n) => ({ ...n.position }))).toEqual([{ x: 0, y: 0 }, { x: 0, y: 0 }, { x: 0, y: 0 }]);
        expect(displayedPosition(model.layoutModeAtom(), model.derivedPositionsAtom(), model.draftAtom().graph.nodes[2])).toEqual({ x: 384, y: 0 });
    });

    it("only the newest request applies: a late answer to a superseded ask is dropped", async () => {
        // Two asks back to back; answer the second first, then the first (stale).
        let resolveFirst: (r: LayoutGraphResult) => void = () => undefined;
        let resolveSecond: (r: LayoutGraphResult) => void = () => undefined;
        let firstAsk = true;
        rpc.layout.mockImplementation(
            () =>
                new Promise<LayoutGraphResult>((resolve) => {
                    if (firstAsk) {
                        firstAsk = false;
                        resolveFirst = resolve;
                    } else {
                        resolveSecond = resolve;
                    }
                }),
        );
        model.requestAutoLayout(800, { width: 144, height: 76 });
        model.requestAutoLayout(800, { width: 144, height: 76 });
        resolveSecond(rowLayout({ nodes: [{ id: "n0" }, { id: "n1" }, { id: "n2" }], edges: [], tile: { width: 144, height: 76 }, wrapWidth: 800 }, 1000));
        await flush();
        expect(model.derivedPositionsAtom()).toEqual({ n0: { x: 1000, y: 0 }, n1: { x: 1192, y: 0 }, n2: { x: 1384, y: 0 } });
        resolveFirst(rowLayout({ nodes: [{ id: "n0" }, { id: "n1" }, { id: "n2" }], edges: [], tile: { width: 144, height: 76 }, wrapWidth: 800 }, 0));
        await flush();
        expect(model.derivedPositionsAtom()).toEqual({ n0: { x: 1000, y: 0 }, n1: { x: 1192, y: 0 }, n2: { x: 1384, y: 0 } });
    });

    it("switching to Manual invalidates a layout still in flight: its late answer writes nothing back", async () => {
        let resolveAsk: (r: LayoutGraphResult) => void = () => undefined;
        rpc.layout.mockImplementation(() => new Promise<LayoutGraphResult>((resolve) => (resolveAsk = resolve)));
        model.requestAutoLayout(800, { width: 144, height: 76 });
        model.setLayoutMode("manual");
        resolveAsk(rowLayout({ nodes: [{ id: "n0" }, { id: "n1" }, { id: "n2" }], edges: [], tile: { width: 144, height: 76 }, wrapWidth: 800 }));
        await flush();
        expect(model.derivedPositionsAtom()).toBeNull();
    });

    it("a failed ask (null) leaves the previous derived positions standing", async () => {
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        rpc.layout.mockResolvedValue(null);
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        expect(model.derivedPositionsAtom()).toEqual({ n0: { x: 0, y: 0 }, n1: { x: 192, y: 0 }, n2: { x: 384, y: 0 } });
    });
});

describe("saving in Auto", () => {
    it("bakes the derived positions into the saved graph (a node added in Auto must not reopen as Manual overlap)", async () => {
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        const added = model.addNode("variables", { x: 500, y: 300 });
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        await model.save();
        await flush();
        const saved = rpc.upsert.mock.calls.at(-1)?.[0] as DroneDefinition;
        expect(saved.graph.nodes.map((n) => ({ ...n.position }))).toEqual([
            { x: 0, y: 0 },
            { x: 192, y: 0 },
            { x: 384, y: 0 },
            { x: 576, y: 0 },
        ]);
        expect(saved.graph.nodes[3].id).toBe(added.id);
        // The session stays in Auto; only the stored positions took the derived ones.
        expect(model.layoutModeAtom()).toBe("auto");
    });
});

describe("tidy up", () => {
    it("bakes the derived positions into the draft and switches to Manual", async () => {
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        model.tidyUpLayout();
        expect(model.layoutModeAtom()).toBe("manual");
        expect(model.derivedPositionsAtom()).toBeNull();
        expect(model.draftAtom().graph.nodes.map((n) => ({ ...n.position }))).toEqual([{ x: 0, y: 0 }, { x: 192, y: 0 }, { x: 384, y: 0 }]);
    });

    it("does nothing before the engine has answered", () => {
        model.tidyUpLayout();
        expect(model.layoutModeAtom()).toBe("auto");
        expect(model.draftAtom().graph.nodes.map((n) => ({ ...n.position }))).toEqual([{ x: 0, y: 0 }, { x: 0, y: 0 }, { x: 0, y: 0 }]);
    });
});

describe("switching Auto to Manual", () => {
    it("on a position-less graph keeps the derived layout instead of piling tiles at the origin", async () => {
        // This graph opened in Auto because every stored position is 0,0, so it has no
        // stored layout to fall back to: switching to Manual must bake the derived
        // positions, not drop them (Manual would draw every tile at the origin).
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        model.setLayoutMode("manual");
        expect(model.derivedPositionsAtom()).toBeNull();
        expect(model.derivedBendsAtom()).toBeNull();
        expect(model.draftAtom().graph.nodes.map((n) => ({ ...n.position }))).toEqual([{ x: 0, y: 0 }, { x: 192, y: 0 }, { x: 384, y: 0 }]);
        expect(displayedPosition(model.layoutModeAtom(), model.derivedPositionsAtom(), model.draftAtom().graph.nodes[2])).toEqual({ x: 384, y: 0 });
    });

    it("on a hand-placed graph leaves the stored positions untouched", async () => {
        stored = droneWith([{ x: 10, y: 20 }, { x: 300, y: 20 }, { x: 10, y: 140 }]);
        await model.openDrone("d1");
        await flush();
        expect(model.layoutModeAtom()).toBe("manual");
        model.setLayoutMode("auto");
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        model.setLayoutMode("manual");
        expect(model.draftAtom().graph.nodes.map((n) => ({ ...n.position }))).toEqual([{ x: 10, y: 20 }, { x: 300, y: 20 }, { x: 10, y: 140 }]);
    });

    it("still keeps the layout when a node was added in Auto (its drop position must not defeat the bake)", async () => {
        // A node added in Auto carries a stored drop position, so "every stored position
        // at the origin" stops holding mid-session. The bake gate is session state (the
        // graph opened in Auto), not a re-read of stored positions: Manual keeps the
        // derived row, added node included, instead of piling the rest at the origin.
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        model.addNode("variables", { x: 500, y: 300 });
        model.requestAutoLayout(800, { width: 144, height: 76 });
        await flush();
        model.setLayoutMode("manual");
        expect(model.draftAtom().graph.nodes.map((n) => ({ ...n.position }))).toEqual([
            { x: 0, y: 0 },
            { x: 192, y: 0 },
            { x: 384, y: 0 },
            { x: 576, y: 0 },
        ]);
    });
});

describe("the re-flow glide", () => {
    /** Capture animation frames instead of running them: the test steps time itself. */
    function fakeFrames() {
        let now = 1000;
        let pending: FrameRequestCallback | null = null;
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
            pending = cb;
            return 1;
        });
        vi.stubGlobal("cancelAnimationFrame", () => {
            pending = null;
        });
        const spy = vi.spyOn(performance, "now").mockImplementation(() => now);
        return {
            step(ms: number) {
                now += ms;
                const cb = pending;
                pending = null;
                cb?.(now);
            },
            cleanup() {
                spy.mockRestore();
                vi.unstubAllGlobals();
            },
        };
    }

    it("glides the drawn positions from the old layout to the new one, then settles on the derived ones", async () => {
        const frames = fakeFrames();
        try {
            model.requestAutoLayout(800, { width: 144, height: 76 });
            await flush();
            // The first layout has nothing to glide from: it snaps.
            expect(model.animatedPositionsAtom()).toBeNull();
            rpc.layout.mockImplementation(async (input: LayoutGraphInput) => rowLayout(input, 192));
            model.requestAutoLayout(800, { width: 144, height: 76 });
            await flush();
            expect(model.derivedPositionsAtom()?.n1).toEqual({ x: 384, y: 0 });
            expect(model.animatedPositionsAtom()).toEqual({ n0: { x: 0, y: 0 }, n1: { x: 192, y: 0 }, n2: { x: 384, y: 0 } });
            frames.step(75);
            // Half the time, ease-out cubic at 0.875: most of the way there.
            expect(model.animatedPositionsAtom()?.n1.x).toBeCloseTo(192 + 192 * 0.875);
            frames.step(75);
            expect(model.animatedPositionsAtom()).toBeNull();
            expect(model.derivedPositionsAtom()?.n1).toEqual({ x: 384, y: 0 });
        } finally {
            frames.cleanup();
        }
    });

    it("cancelLayoutAnimation settles the tiles at their derived positions", async () => {
        const frames = fakeFrames();
        try {
            model.requestAutoLayout(800, { width: 144, height: 76 });
            await flush();
            rpc.layout.mockImplementation(async (input: LayoutGraphInput) => rowLayout(input, 192));
            model.requestAutoLayout(800, { width: 144, height: 76 });
            await flush();
            expect(model.animatedPositionsAtom()).not.toBeNull();
            model.cancelLayoutAnimation();
            expect(model.animatedPositionsAtom()).toBeNull();
            expect(model.derivedPositionsAtom()?.n1).toEqual({ x: 384, y: 0 });
        } finally {
            frames.cleanup();
        }
    });

    it("snaps instead of gliding when the motion policy reduces transitions", async () => {
        motion.reduced = true;
        try {
            model.requestAutoLayout(800, { width: 144, height: 76 });
            await flush();
            rpc.layout.mockImplementation(async (input: LayoutGraphInput) => rowLayout(input, 192));
            model.requestAutoLayout(800, { width: 144, height: 76 });
            await flush();
            expect(model.animatedPositionsAtom()).toBeNull();
            expect(model.derivedPositionsAtom()?.n1).toEqual({ x: 384, y: 0 });
        } finally {
            motion.reduced = false;
        }
    });
});
