// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Reopening a position-less drone whose node/edge ids and topology match the one
 * already laid out in this mounted canvas (a template twin, or the same drone
 * again): the canvas must ask for a fresh layout and fit it, not keep the new
 * graph at its stored positions because the layout cache key did not change.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ layout: vi.fn(), get: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneCardsCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        GetDronePayloadSchemaCommand: () => Promise.resolve(null),
        ListBundlesCommand: () => Promise.resolve([]),
        JobsTemplatesListCommand: () => Promise.resolve({ templates: [] }),
        GetDroneStateCommand: () => Promise.resolve({ revision: "r1", saved_by: "operator", saved_at: 1 }),
        GetDroneCommand: (_c: unknown, args: { id: string }) => rpc.get(args),
        UpsertDroneCommand: (_c: unknown, d: unknown) => Promise.resolve(d),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => undefined }));
vi.mock("./drone-layout-runner", () => ({ layoutGraphInWorker: (input: unknown) => rpc.layout(input) }));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { LayoutGraphInput, LayoutGraphResult } from "./drone-layout";
import { fitViewFor } from "./drone-fit";
import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";

const flush = async () => {
    for (let i = 0; i < 12; i++) await Promise.resolve();
};

/** Every drone has the same ids and topology, like copies of one template. */
const positionless = (id: string): DroneDefinition => ({
    id,
    name: id,
    description: "",
    graph: {
        nodes: [
            { id: "n0", position: { x: 0, y: 0 }, data: { kind: "variables" } },
            { id: "n1", position: { x: 0, y: 0 }, data: { kind: "response" } },
        ],
        edges: [{ id: "e0", source: "n0", target: "n1" }],
    },
    viewport: { x: 0, y: 0, zoom: 1 },
    created_at: 1,
    updated_at: 1,
});

let model: DroneViewModel | null = null;

beforeEach(() => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
        () =>
            ({
                left: 0,
                top: 0,
                width: 800,
                height: 600,
                x: 0,
                y: 0,
                right: 800,
                bottom: 600,
                toJSON() {},
            }) as DOMRect
    );
    vi.stubGlobal(
        "ResizeObserver",
        class {
            observe() {}
            unobserve() {}
            disconnect() {}
        }
    );
});

afterEach(() => {
    cleanup();
    model?.dispose();
    model = null;
    vi.clearAllMocks();
    vi.restoreAllMocks();
});

describe("opening a second position-less drone with an identical structure", () => {
    it("requests a new layout, covers the new draft with it, and fits the view", async () => {
        let asks = 0;
        rpc.layout.mockImplementation(async (input: LayoutGraphInput): Promise<LayoutGraphResult> => {
            const dx = asks++ * 1000;
            return {
                positions: Object.fromEntries(input.nodes.map((n, i) => [n.id, { x: dx + i * 192, y: 0 }])),
                bands: Object.fromEntries(input.nodes.map((n) => [n.id, 0])),
                bends: {},
                loopEdgeIds: [],
                width: 336,
                height: 76,
            };
        });
        rpc.get.mockImplementation(async (args: { id: string }) => positionless(args.id));

        model = new DroneViewModel({
            blockId: "auto-layout-reopen-block",
            meta: () => ({ "drone:section": "drones" }),
        } as unknown as PaneTabHostContext);
        model.showCanvas();
        render(() => <DroneView model={model!} />);
        await flush();

        await model.openDrone("d1");
        await flush();
        expect(rpc.layout).toHaveBeenCalledTimes(1);
        expect(model.layoutModeAtom()).toBe("auto");
        expect(model.derivedPositionsAtom()).toEqual({ n0: { x: 0, y: 0 }, n1: { x: 192, y: 0 } });
        const generationAfterFirst = model.layoutGenerationAtom();

        // Pan away from the fitted view, then open the twin: same ids, same topology.
        model.setViewport({ x: 7, y: 9, zoom: 1 });
        await model.openDrone("d2");
        await flush();

        expect(model.draftAtom().id).toBe("d2");
        expect(model.layoutGenerationAtom()).toBeGreaterThan(generationAfterFirst);
        expect(rpc.layout).toHaveBeenCalledTimes(2);
        expect(model.derivedPositionsAtom()).toEqual({ n0: { x: 1000, y: 0 }, n1: { x: 1192, y: 0 } });

        const fitted = fitViewFor({ minX: 1000, minY: 0, maxX: 1336, maxY: 76 }, { w: 800, h: 600 }, (z) =>
            Math.min(2.5, Math.max(0.2, z))
        );
        expect(model.viewportAtom().zoom).toBeCloseTo(fitted.zoom);
        expect(model.viewportAtom().x).toBeCloseTo(fitted.x);
        expect(model.viewportAtom().y).toBeCloseTo(fitted.y);
    });
});
