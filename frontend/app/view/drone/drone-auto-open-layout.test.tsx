// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Auto layout across two openings in one mounted canvas: the cache key that decides
 * whether to ask the layout worker must tell one graph opening from another, even
 * when both graphs have the same node and edge ids and topology (a template, or the
 * same drone opened again). Otherwise reopening a position-less drone leaves the new
 * graph at its stored positions and the view unfitted.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    layout: vi.fn(),
    get: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneCardsCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        ListBundlesCommand: () => Promise.resolve([]),
        GetDroneStateCommand: () => Promise.resolve({ revision: "r1", saved_by: "operator", saved_at: 1 }),
        GetDronePayloadSchemaCommand: () => Promise.resolve(null),
        GetDroneCommand: () => rpc.get(),
        UpsertDroneCommand: (_c: unknown, d: unknown) => Promise.resolve(d),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => undefined }));
vi.mock("./drone-layout-runner", () => ({ layoutGraphInWorker: (input: unknown) => rpc.layout(input) }));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { LayoutGraphInput, LayoutGraphResult } from "./drone-layout";
import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";

const flush = async () => {
    for (let i = 0; i < 12; i++) await Promise.resolve();
};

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

/** A position-less graph: same ids and topology for every drone, like a template. */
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

describe("opening a second position-less drone in Auto", () => {
    it("asks for a new layout and fits it even when ids and topology match the first", async () => {
        const first = positionless("d1");
        const second = positionless("d2");
        let layouts = 0;
        rpc.layout.mockImplementation(async (input: LayoutGraphInput): Promise<LayoutGraphResult> => {
            const dx = layouts++ * 1000;
            return {
                positions: { n0: { x: dx, y: 0 }, n1: { x: dx + 192, y: 0 } },
                bands: { n0: 0, n1: 0 },
                bends: {},
                loopEdgeIds: [],
                width: 336,
                height: 76,
            };
        });
        rpc.get.mockResolvedValueOnce(first).mockResolvedValueOnce(second);

        model = new DroneViewModel({ blockId: "auto-open-block", meta: () => ({ "drone:section": "drones" }) } as unknown as PaneTabHostContext);
        model.showCanvas();
        render(() => <DroneView model={model!} />);
        await flush();

        await model.openDrone("d1");
        await flush();
        expect(rpc.layout).toHaveBeenCalledTimes(1);
        expect(model.layoutModeAtom()).toBe("auto");
        expect(model.derivedPositionsAtom()).toEqual({ n0: { x: 0, y: 0 }, n1: { x: 192, y: 0 } });

        // Move the view away from where a fit would put it, then open the same shape again.
        const openingBefore = model.layoutOpeningAtom();
        model.setViewport({ x: 7, y: 9, zoom: 1 });
        await model.openDrone("d2");
        await flush();
        expect(model.layoutOpeningAtom()).toBeGreaterThan(openingBefore);
        expect(model.draftAtom().id).toBe("d2");

        expect(rpc.layout).toHaveBeenCalledTimes(2);
        expect(model.derivedPositionsAtom()).toEqual({ n0: { x: 1000, y: 0 }, n1: { x: 1192, y: 0 } });
        // The second layout also fitted the view (span x 1000..1336, y 0..76 in an 800x600 canvas).
        const zoom = Math.min((800 - 80) / 336, (600 - 80) / 76, 2.5);
        expect(model.viewportAtom().zoom).toBeCloseTo(zoom);
        expect(model.viewportAtom().x).toBeCloseTo(400 - (1000 + 168) * zoom);
        expect(model.viewportAtom().y).toBeCloseTo(300 - 38 * zoom);
    });
});
