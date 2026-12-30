// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The map in its pane over time: opened, zoomed, panned, resized and refitted, and with agents that come and go. */

import { createMemo, createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { compactNameSize, useAtlasFittedMap, useStandingGraph, type AtlasFittedMap } from "./atlas-fitted-map";
import { buildAtlasGraph, type AtlasAgent, type AtlasGraph, type AtlasMachine } from "./atlas-graph";
import { COMPACT_H, NODE_H, NODE_W, type NodeHeights, type PaneShape, MIN_READABLE_K } from "./atlas-layout";
import type { AtlasLayoutMode } from "./atlas-layout-mode";
import { useAtlasPanZoom, type AtlasPanZoom } from "./atlas-pan-zoom";

const MACHINES: AtlasMachine[] = ["h1", "h2"].map((key) => ({ key, title: key, badge: "LAN", platform: null, stale: false, seenAtMs: null }));

function agent(name: string, m: string, lead?: string): AtlasAgent {
    return {
        key: `${m}/${name}`,
        name,
        state: "idle",
        machine: m,
        agentId: `id-${name}`,
        seat: lead ? { role: "worker", qualifier: null, lead: { id: `id-${lead}`, name: lead }, area: null } : null,
    } as unknown as AtlasAgent;
}

/** A lead with 25 reports, six of them leads, and `solo` agents with no lead. */
function fleet(solo = 4): AtlasGraph {
    const agents = [agent("top", "h1")];
    for (let i = 0; i < 25; i++) agents.push(agent(`t${i}`, i < 18 ? "h1" : "h2", "top"));
    for (let i = 0; i < 6; i++) agents.push(agent(`u${i}`, "h1", `t${i}`), agent(`v${i}`, "h1", `t${i}`));
    for (let i = 0; i < solo; i++) agents.push(agent(`s${i}`, "h2"));
    return buildAtlasGraph(MACHINES, agents);
}

const FRAME_MS = 16;
let resized: () => void = () => {};
beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("requestAnimationFrame", (run: () => void) => setTimeout(run, FRAME_MS));
    vi.stubGlobal("cancelAnimationFrame", (id: ReturnType<typeof setTimeout>) => clearTimeout(id));
    vi.stubGlobal(
        "ResizeObserver",
        class {
            constructor(run: () => void) {
                resized = run;
            }
            observe() {}
            disconnect() {}
        }
    );
});
afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

interface Rig {
    zoom: AtlasPanZoom;
    map: AtlasFittedMap;
    setGraph: (g: AtlasGraph) => void;
    setMode: (m: AtlasLayoutMode) => void;
    resize: (pane: PaneShape) => void;
    drag: (dx: number, dy: number) => () => void;
}

/** The pane as the view wires it, `pane` in size. */
function rig(pane: PaneShape, run: (r: Rig) => void, first = fleet(), mode0: AtlasLayoutMode = "machine") {
    const el = {
        clientWidth: pane.w,
        clientHeight: pane.h,
        setPointerCapture: () => {},
        getBoundingClientRect: () => ({ left: 0, top: 0, width: el.clientWidth, height: el.clientHeight }),
    };
    let made!: Rig;
    const dispose = createRoot((done) => {
        const [graph, setGraph] = createSignal(first);
        const [mode, setMode] = createSignal<AtlasLayoutMode>(mode0);
        let map!: AtlasFittedMap;
        const zoom = useAtlasPanZoom(() => map.layout(), mode, () => {});
        const heights = createMemo<NodeHeights>(() => new Map());
        map = useAtlasFittedMap({ graph: useStandingGraph(graph, zoom.moving), mode, heights, zoom });
        zoom.setViewport(el as unknown as HTMLDivElement);
        const event = (clientX: number, clientY: number) => ({ button: 0, pointerId: 1, clientX, clientY, target: { closest: () => null } }) as unknown as PointerEvent;
        made = {
            zoom,
            map,
            setGraph,
            setMode,
            resize: (next) => {
                el.clientWidth = next.w;
                el.clientHeight = next.h;
                resized();
            },
            drag: (dx, dy) => {
                zoom.onPointerDown(event(100, 100));
                zoom.onPointerMove(event(100 + dx, 100 + dy));
                vi.advanceTimersByTime(FRAME_MS);
                return () => zoom.onPointerUp(event(100 + dx, 100 + dy));
            },
        };
        return done;
    });
    run(made);
    dispose();
}

/** Every agent of `graph` is drawn, and every card is inside `pane`. */
function expectFitted(r: Rig, pane: PaneShape, graph: AtlasGraph) {
    const { nodes } = r.map.layout();
    const { x, y, k } = r.zoom.view();
    expect(new Set(nodes.keys())).toEqual(new Set(graph.regions.flatMap((g) => g.shown.map((a) => a.key))));
    for (const [key, p] of nodes) {
        const [l, t] = [x + p.x * k, y + p.y * k];
        expect(l >= 0 && t >= 0 && l + NODE_W * k <= pane.w && t + (p.h ?? NODE_H) * k <= pane.h, `${key} is in the pane`).toBe(true);
    }
}

const PANES: PaneShape[] = [
    { w: 1400, h: 350 },
    { w: 440, h: 880 },
    { w: 440, h: 260 },
    { w: 1700, h: 910 },
];
const wheel = (deltaY: number) => ({ deltaY, deltaMode: 0, clientX: 60, clientY: 60, ctrlKey: false, metaKey: false, preventDefault: () => {} }) as unknown as WheelEvent;

describe("the map fits its pane", () => {
    it("when it opens, in the same step, with nothing to click", () => {
        for (const mode of ["machine", "seat"] as const) for (const pane of PANES) rig(pane, (r) => expectFitted(r, pane, fleet()), fleet(), mode);
    });

    it("with Refit after a zoom, after a pan, and after a resize that has not settled", () => {
        for (const pane of PANES) {
            rig(pane, (r) => {
                const first = r.zoom.view();
                for (let i = 0; i < 4; i++) r.zoom.zoomBy(1.25);
                expect(r.zoom.view().k).toBeGreaterThan(first.k * 1.3);
                r.map.refit();
                expectFitted(r, pane, fleet());
                expect(r.zoom.view()).toEqual(first);

                r.drag(-300, -200)();
                r.map.refit();
                expectFitted(r, pane, fleet());
                expect(r.zoom.view()).toEqual(first);

                r.zoom.zoomBy(1.25);
                const narrow = { w: Math.round(pane.w * 0.7), h: pane.h };
                r.resize(narrow);
                r.map.refit();
                expectFitted(r, narrow, fleet());
                // What it ends in is the best for the pane as it is now: opening it at this size gives the same.
                const refitted = r.zoom.view();
                rig(narrow, (fresh) => expect(refitted).toEqual(fresh.zoom.view()));
            });
        }
    });

    it("through a resize and once it has settled", () => {
        rig(PANES[0], (r) => {
            for (const pane of [{ w: 1000, h: 350 }, { w: 500, h: 700 }]) {
                r.resize(pane);
                expectFitted(r, pane, fleet());
            }
            vi.advanceTimersByTime(200);
            expectFitted(r, { w: 500, h: 700 }, fleet());
            rig({ w: 500, h: 700 }, (fresh) => expect(r.zoom.view().k).toBeCloseTo(fresh.zoom.view().k));
        });
    });

    it("after every change of a fleet that never stops changing", () => {
        for (const pane of PANES) {
            rig(pane, (r) => {
                for (let i = 0; i < 40; i++) {
                    const g = fleet((i * 7) % 23);
                    r.setGraph(g);
                    expectFitted(r, pane, g);
                    vi.advanceTimersByTime(50);
                }
            });
        }
    });

    it("again when the layout is changed, though the person had zoomed", () => {
        rig(PANES[1], (r) => {
            r.zoom.zoomBy(2);
            r.setMode("seat");
            expectFitted(r, PANES[1], fleet());
        });
    });
});

describe("a map the person has moved", () => {
    it("stays where they put it when agents come or go: the card in the middle of the pane does not move", () => {
        rig(PANES[3], (r) => {
            r.zoom.zoomBy(1.6);
            const at = (key: string) => {
                const p = r.map.layout().nodes.get(key)!;
                const v = r.zoom.view();
                return [v.x + p.x * v.k, v.y + p.y * v.k];
            };
            const middle = [...r.map.layout().nodes.keys()].sort((a, b) => {
                const far = (key: string) => Math.hypot(at(key)[0] + 70 - 850, at(key)[1] + 18 - 455);
                return far(a) - far(b);
            })[0];
            const [x, y] = at(middle);
            const { k } = r.zoom.view();
            const g = buildAtlasGraph(MACHINES, [agent("new", "h1", "t0"), ...fleet(9).regions.flatMap((q) => q.shown)]);
            r.setGraph(g);
            expect(r.map.layout().nodes.has("h1/new")).toBe(true);
            expect(r.zoom.view().k).toBe(k);
            expect(at(middle)[0]).toBeCloseTo(x);
            expect(at(middle)[1]).toBeCloseTo(y);
        });
    });

    it("does not change at all under a drag or a turning wheel; who came meanwhile is placed when the hand rests", () => {
        rig(PANES[0], (r) => {
            const release = r.drag(40, 10);
            const [layout, view] = [r.map.layout(), r.zoom.view()];
            r.setGraph(fleet(12));
            expect(r.map.layout()).toBe(layout);
            expect(r.zoom.view()).toEqual(view);
            release();
            expect(r.map.layout().nodes.has("h2/s11")).toBe(true);

            r.zoom.onWheel(wheel(-100));
            const count = r.map.layout().nodes.size;
            r.setGraph(fleet(15));
            expect(r.map.layout().nodes.size).toBe(count);
            vi.advanceTimersByTime(500);
            expect(r.map.layout().nodes.size).toBe(count + 3);
        });
    });

    it("says nothing is moving calmly on opening, and that it is when an agent comes", () => {
        rig(PANES[0], (r) => {
            r.setGraph(fleet(5));
            expect(r.map.calm()).toBe(false);
            vi.advanceTimersByTime(600);
            r.setGraph(fleet(6));
            expect(r.map.calm()).toBe(true);
            vi.advanceTimersByTime(500);
            expect(r.map.calm()).toBe(false);
        });
    });
});

describe("what an update of an agent does not do", () => {
    it("makes no new layout for the same agents, whatever they are doing", () => {
        rig(PANES[0], (r) => {
            const layout = r.map.layout();
            const again = fleet();
            for (const region of again.regions) for (const a of region.shown) a.state = "working";
            r.setGraph(again);
            expect(r.map.layout()).toBe(layout);
        });
    });
});

describe("a pane too small for whole cards", () => {
    it("says so, with names that are 9 px or more on screen, and shows whole cards once the person zooms in", () => {
        rig(PANES[2], (r) => {
            expect(r.map.compact()).toBe(true);
            const { k } = r.zoom.view();
            expect(compactNameSize(k) * k).toBeGreaterThanOrEqual(9);
            expect([...r.map.layout().nodes.values()].every((p) => p.h === COMPACT_H)).toBe(true);
            r.zoom.zoomBy(2.5);
            expect(r.map.compact()).toBe(false);
            expect([...r.map.layout().nodes.values()].every((p) => p.h === undefined)).toBe(true);
        });
    });

    it("moves the same cards when it is dragged, also where whole cards could be read: only a zoom in brings those back", () => {
        // A pane where the short cards fit at a scale that whole cards, which are taller, would be readable at.
        const heights = Array.from({ length: 40 }, (_, i) => 240 + i * 8);
        let found = 0;
        for (const h of heights) {
            rig({ w: 1400, h }, (r) => {
                if (!r.map.compact() || r.zoom.scale() < MIN_READABLE_K) return;
                found++;
                const layout = r.map.layout();
                r.drag(40, 20)();
                expect(r.zoom.touched()).toBe(true);
                expect(r.map.compact()).toBe(true);
                expect(r.map.layout()).toBe(layout);
                r.zoom.zoomBy(1.25);
                expect(r.map.compact()).toBe(false);
                r.zoom.zoomBy(1 / 1.25 / 1.25);
                expect(r.map.compact()).toBe(true);
            });
        }
        expect(found).toBeGreaterThan(0);
    });
});
