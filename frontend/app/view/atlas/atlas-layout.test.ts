// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { buildAtlasGraph, type AtlasAgent, type AtlasExtras, type AtlasGraph, type AtlasMachine } from "./atlas-graph";
import {
    COMPACT_H,
    FIT_MARGIN,
    FIT_MAX_K,
    fitMap,
    fitScale,
    formMap,
    gapsAt,
    MAX_SPREAD,
    MIN_READABLE_K,
    MIN_SPREAD,
    NODE_H,
    NODE_W,
    nodeHeight,
    STRIP_H,
    TASK_LINE_H,
    TASKS_GAP,
    TASKS_PAD_BOTTOM,
    wholeCardsFit,
    type AtlasLayout,
    type PaneShape,
    type Placed,
} from "./atlas-layout";
import { compactNameSize } from "./atlas-fitted-map";
import type { AtlasLayoutMode } from "./atlas-layout-mode";
import { fitView } from "./atlas-viewport";

const machine = (key: string): AtlasMachine => ({
    key,
    title: key,
    badge: "LAN",
    platform: null,
    stale: false,
    seenAtMs: null,
});

function agent(name: string, m: string, lead?: string, state: AtlasAgent["state"] = "idle"): AtlasAgent {
    return {
        key: `${m}/${name}`,
        name,
        provider: null,
        state,
        line: null,
        machine: m,
        agentId: `id-${name}`,
        seat: lead ? { role: "worker", qualifier: null, lead: { id: `id-${lead}`, name: lead }, area: null } : null,
        contextTokens: null,
        currentTool: null,
        blockId: null,
        runtimeId: null,
        remote: false,
        stale: false,
    };
}

const MODES: AtlasLayoutMode[] = ["machine", "seat"];
const PANES: Record<string, PaneShape> = {
    wide: { w: 1400, h: 330 },
    tall: { w: 440, h: 850 },
    small: { w: 440, h: 230 },
    full: { w: 1700, h: 890 },
};

/** A whole card's name at life size (atlas.scss `--text-xs`). */
const WHOLE_NAME_PX = 11;

const bottom = (p: Placed) => p.y + (p.h ?? NODE_H);

/** No card on another, every card inside the map, and by machine every card inside its host's group and no other. */
function expectSound(l: AtlasLayout, graph: AtlasGraph) {
    const placed = [...l.nodes];
    for (let i = 0; i < placed.length; i++) {
        const [key, p] = placed[i];
        expect(p.x >= 0 && p.y >= 0 && p.x + NODE_W <= l.width + 1e-6 && bottom(p) <= l.height + 1e-6, `${key} is on the map`).toBe(true);
        for (let j = i + 1; j < placed.length; j++) {
            const [other, q] = placed[j];
            const apart = p.x + NODE_W <= q.x || q.x + NODE_W <= p.x || bottom(p) <= q.y || bottom(q) <= p.y;
            expect(apart, `${key} and ${other}`).toBe(true);
        }
    }
    for (const box of l.regions) {
        const own = new Set(graph.regions.find((r) => r.key === box.key)!.shown.map((a) => a.key));
        for (const [key, p] of l.nodes) {
            const inside = p.x >= box.x - 1e-6 && p.x + NODE_W <= box.x + box.w + 1e-6 && p.y >= box.y - 1e-6 && bottom(p) <= box.y + box.h + 1e-6;
            if (own.has(key)) expect(inside, `${key} is in ${box.key}`).toBe(true);
        }
    }
}

/** A lead with `n` reports, the first `leading` of which have three reports each, and `loners` agents with no lead. */
function bigLead(n: number, leading: number, loners = 0): AtlasGraph {
    const agents = [agent("boss", "a")];
    for (let i = 0; i < n; i++) agents.push(agent(`r${i}`, "a", "boss"));
    for (let i = 0; i < leading; i++) for (let j = 0; j < 3; j++) agents.push(agent(`r${i}s${j}`, "a", `r${i}`));
    for (let i = 0; i < loners; i++) agents.push(agent(`solo${i}`, "a"));
    return buildAtlasGraph([machine("a")], agents);
}

/** Like the fleet the map was cut off with: six hosts, one lead with 25 reports on several hosts, six of them leads. */
function realFleet(more = 0): AtlasGraph {
    const machines = ["h1", "h2", "h3", "h4", "h5", "h6"].map(machine);
    const agents = [agent("top", "h1"), agent("second", "h1")];
    for (let i = 0; i < 25; i++) agents.push(agent(`t${i}`, i < 16 ? "h1" : machines[1 + (i % 5)].key, "top"));
    for (let i = 0; i < 6; i++) agents.push(agent(`s${i}`, "h1", "second"));
    for (let i = 0; i < 8; i++) agents.push(agent(`u${i}`, "h2", "t0"));
    for (let i = 1; i < 6; i++) agents.push(agent(`v${i}`, i < 3 ? "h1" : "h4", `t${i}`));
    for (let i = 0; i < 3 + more; i++) agents.push(agent(`solo${i}`, machines[i % 6].key));
    return buildAtlasGraph(machines, agents);
}

const chain = (n: number) =>
    buildAtlasGraph([machine("a")], Array.from({ length: n }, (_, i) => agent(`c${i}`, "a", i ? `c${i - 1}` : undefined)));

const GRAPHS: Record<string, AtlasGraph> = {
    "one agent": buildAtlasGraph([machine("a")], [agent("x", "a")]),
    "a lead with 25 reports, six of them leads": bigLead(25, 6),
    "a lead with 60 reports": bigLead(60, 0),
    "the real fleet's shape": realFleet(),
    "a busy day": realFleet(70),
    "200 agents with no lead": bigLead(0, 0, 200),
    "seven leads in a line": chain(7),
};

describe("the whole map is in the pane", () => {
    for (const [name, graph] of Object.entries(GRAPHS)) {
        it(`with ${name}, in every pane and both layouts, with no card on another`, () => {
            for (const mode of MODES) {
                for (const [shape, pane] of Object.entries(PANES)) {
                    const { layout, k } = fitMap(graph, mode, pane);
                    expect(layout.nodes.size).toBe(graph.regions.reduce((n, r) => n + r.shown.length, 0));
                    expectSound(layout, graph);
                    const v = fitView(layout.width, layout.height, pane.w, pane.h);
                    expect(v.k).toBeCloseTo(k);
                    for (const [key, p] of layout.nodes) {
                        const [x, y] = [v.x + p.x * v.k, v.y + p.y * v.k];
                        expect(x >= 0 && y >= 0 && x + NODE_W * v.k <= pane.w && v.y + bottom(p) * v.k <= pane.h, `${key}, ${mode}, ${shape}`).toBe(true);
                    }
                }
            }
        });
    }

    // One side always reaches the pane's margin (or the cards are at their largest), so this asks how much of the other the
    // map takes. What stays empty is less than one more column or a short last row; the least measured here is 0.78.
    it("uses at least 75% of the pane, for a fleet that is not a handful", () => {
        for (const name of ["a lead with 25 reports, six of them leads", "a lead with 60 reports", "the real fleet's shape", "a busy day", "200 agents with no lead"]) {
            for (const mode of MODES) {
                for (const [shape, pane] of Object.entries(PANES)) {
                    const { layout, k } = fitMap(GRAPHS[name], mode, pane);
                    const share = (layout.width * k * layout.height * k) / ((pane.w - FIT_MARGIN * 2) * (pane.h - FIT_MARGIN * 2));
                    if (k < FIT_MAX_K) expect(share, `${name}, ${mode}, ${shape}`).toBeGreaterThanOrEqual(0.75);
                }
            }
        }
    });

    it("shows names of 8 px or more in a wide, a tall and a full pane, and whole cards where those are", () => {
        for (const mode of MODES) {
            for (const pane of [PANES.wide, PANES.tall, PANES.full]) {
                const { form, k } = fitMap(realFleet(), mode, pane);
                expect(form.compact ? compactNameSize(k) * k : WHOLE_NAME_PX * k).toBeGreaterThan(7.9);
            }
            expect(fitMap(realFleet(), mode, PANES.full).form.compact).toBe(false);
        }
    });

    // Whatever fits a pane fits a larger one. (Whole cards that have just become readable are smaller than the compact ones
    // before them, so only pictures of the same cards are compared.)
    it("never shows smaller cards in a larger pane", () => {
        for (const mode of MODES) {
            for (const grow of [(n: number) => ({ w: 400 + n * 16, h: 320 }), (n: number) => ({ w: 432, h: 304 + n * 16 })]) {
                // The largest cards of every smaller pane, for each kind of card and gap.
                const most = new Map<string, number>();
                for (let n = 0; n <= 80; n++) {
                    const { form, k } = fitMap(realFleet(), mode, grow(n));
                    const look = `${form.compact}, ${form.spread}`;
                    expect(k, `${mode}, ${JSON.stringify(grow(n))}`).toBeGreaterThanOrEqual((most.get(look) ?? 0) * 0.995 - 1e-9);
                    most.set(look, Math.max(k, most.get(look) ?? 0));
                }
            }
        }
    });

    it("forms a taller picture for a tall pane than for a wide one, from the same agents", () => {
        for (const mode of MODES) {
            const [tall, wide] = [fitMap(realFleet(), mode, PANES.tall).layout, fitMap(realFleet(), mode, PANES.wide).layout];
            expect(tall.height / tall.width).toBeGreaterThan(wide.height / wide.width);
        }
    });

    it("lays out nothing for no agents, and an empty fleet in a pane without throwing", () => {
        const none = buildAtlasGraph([machine("a")], []);
        for (const mode of MODES) expect(fitMap(none, mode, PANES.tall).layout).toMatchObject({ width: 0, height: 0 });
        expect(fitMap(realFleet(), "machine", { w: 0, h: 0 }).layout.nodes.size).toBeGreaterThan(0);
    });

    it("lays the fleet out in a pane with no more room than the margins", () => {
        for (const pane of [{ w: 320, h: 16 }, { w: 16, h: 320 }, { w: 1, h: 1 }, { w: 20, h: 20 }]) {
            for (const mode of MODES) {
                const { layout, k, form } = fitMap(realFleet(), mode, pane);
                expect(layout.nodes.size).toBeGreaterThan(0);
                expect(k).toBeGreaterThan(0);
                expect(fitMap(realFleet(), mode, pane, undefined, form).k).toBeGreaterThan(0);
            }
        }
    });
});

describe("a pane too small for whole cards", () => {
    it("drops the words before the gaps: first a state and a name in larger letters, then closer gaps", () => {
        const g = realFleet();
        const looks = [1100, 800, 440, 300].map((w) => fitMap(g, "seat", { w, h: Math.round(w * 0.52) }).form);
        expect(looks.map((f) => [f.compact, f.spread])).toEqual([
            [false, 1],
            [true, 1],
            [true, MIN_SPREAD],
            [true, MIN_SPREAD],
        ]);
    });

    it("gives every card the height of one line, whatever tasks its agent has", () => {
        const { layout, form } = fitMap(realFleet(), "machine", PANES.small, new Map([["h1/top", nodeHeight(3)]]));
        expect(form.compact).toBe(true);
        for (const p of layout.nodes.values()) expect(p.h).toBe(COMPACT_H);
    });

    it("goes back to whole cards only with room to spare, so it does not flicker at the edge", () => {
        const g = realFleet();
        // The narrowest pane of this height that shows whole cards by itself.
        let w = 300;
        while (fitMap(g, "seat", { w, h: 500 }).form.compact) w += 10;
        const small = fitMap(g, "seat", { w: w - 10, h: 500 }).form;
        expect(small.compact).toBe(true);
        expect(fitMap(g, "seat", { w, h: 500 }, undefined, small).form.compact).toBe(true);
        // With far fewer agents there is room again.
        expect(fitMap(bigLead(6, 0), "seat", { w, h: 500 }, undefined, small).form.compact).toBe(false);
    });
});

describe("who stands where", () => {
    const small = (extra: AtlasAgent[] = []) =>
        buildAtlasGraph([machine("a")], [agent("boss", "a"), agent("w1", "a", "boss"), agent("w2", "a", "boss"), ...extra]);

    it("puts every lead above all its reports, and a top one over the middle of them", () => {
        for (const graph of Object.values(GRAPHS)) {
            for (const mode of MODES) {
                for (const pane of Object.values(PANES)) {
                    const { nodes } = fitMap(graph, mode, pane).layout;
                    const host = (key: string) => key.split("/")[0];
                    for (const e of graph.edges) {
                        // By machine, a line between two hosts places nothing.
                        if (mode === "machine" && host(e.from) !== host(e.to)) continue;
                        expect(nodes.get(e.to)!.y, `${e.from} over ${e.to}`).toBeGreaterThan(nodes.get(e.from)!.y);
                    }
                }
            }
        }
        const { nodes } = fitMap(small(), "machine", { w: 900, h: 400 }).layout;
        const [boss, w1, w2] = ["boss", "w1", "w2"].map((n) => nodes.get(`a/${n}`)!);
        expect(w1.y).toBe(w2.y);
        expect(boss.x).toBeCloseTo((w1.x + w2.x) / 2);
    });

    it("wraps the reports of a lead whose reports lead others", () => {
        const { layout } = fitMap(bigLead(25, 6), "seat", PANES.tall);
        expect(layout.width).toBeLessThan(5 * (NODE_W + gapsAt().x) + gapsAt().pad * 2);
        // Each of those still stands right over its own reports.
        for (let i = 0; i < 6; i++) {
            const lead = layout.nodes.get(`a/r${i}`)!;
            const first = layout.nodes.get(`a/r${i}s0`)!;
            expect(first.y - bottom(lead)).toBeCloseTo(layout.gaps.level);
        }
    });

    it("leaves a lead's reports in one row when the pane is wide enough for it", () => {
        expect(fitMap(bigLead(9, 0), "machine", { w: 2400, h: 220 }).layout.wrapped.size).toBe(0);
    });

    it("puts the agents with no lead and no reports after the trees", () => {
        const { nodes } = fitMap(small([agent("solo", "a")]), "machine", { w: 300, h: 600 }).layout;
        expect(nodes.get("a/solo")!.y).toBeGreaterThan(nodes.get("a/w1")!.y);
    });

    it("gives a host of only stopped agents no room", () => {
        const g = buildAtlasGraph(
            [machine("a"), machine("b")],
            [agent("x", "a"), agent("y", "a", undefined, "stopped"), agent("z", "b", undefined, "stopped")]
        );
        const l = fitMap(g, "machine", PANES.wide).layout;
        const [a, b] = l.regions;
        expect(a.h).toBe(STRIP_H + l.gaps.side + NODE_H);
        expect(b).toMatchObject({ w: 0, h: 0 });
        expect(l.nodes.size).toBe(1);
        expect(l.width).toBe(a.w + l.gaps.pad * 2);
    });

    it("keeps agents in a lead cycle, not lost", () => {
        const [a, b] = [agent("a1", "m", "a2"), agent("a2", "m", "a1")];
        const cycle: AtlasGraph = {
            regions: [{ ...machine("m"), shown: [a, b], folded: [], orphans: [] }],
            edges: [
                { from: "m/a2", to: "m/a1", kind: "lead" },
                { from: "m/a1", to: "m/a2", kind: "lead" },
            ],
            alsoEdges: [],
        };
        for (const mode of MODES) expect(fitMap(cycle, mode, PANES.wide).layout.nodes.size).toBe(2);
    });

    it("stands a container no agent uses with its machine's agents, or by seat with those that have no lead", () => {
        const extras: AtlasExtras = {
            orphans: [{ key: "container:c1", machine: "a", name: "c1", state: "running", image: "i:1", sinceMs: 0 }],
        };
        const g = buildAtlasGraph([machine("a"), machine("b")], [agent("boss", "a"), agent("w1", "a", "boss"), agent("y", "b")], extras);
        const l = fitMap(g, "machine", PANES.wide).layout;
        const p = l.nodes.get("container:c1")!;
        const box = l.regions.find((r) => r.key === "a")!;
        const over = [box.x - p.x, p.x + NODE_W - box.x - box.w, box.y - p.y, bottom(p) - box.y - box.h];
        for (const by of over) expect(by).toBeLessThan(0.01);
        const seat = fitMap(g, "seat", PANES.wide).layout;
        expect(seat.regions).toEqual([]);
        expect(seat.nodes.size).toBe(4);
        expectSound(seat, g);
    });

    it("gives the same picture for the same agents and pane", () => {
        for (const mode of MODES) expect(fitMap(realFleet(), mode, PANES.tall)).toEqual(fitMap(realFleet(), mode, PANES.tall));
    });
});

describe("whose report a card is", () => {
    it("is plain: under a lead's reports, a card of another lead stands clearly farther away than their own rows do", () => {
        for (const [name, graph] of Object.entries(GRAPHS)) {
            for (const mode of MODES) {
                // By machine a report on another host than its lead stands in its own host's grid, under nobody.
                const host = (key: string) => (mode === "machine" ? key.split("/")[0] : "");
                const leadOf = new Map(graph.edges.filter((e) => host(e.from) === host(e.to)).map((e) => [e.to, e.from]));
                for (const [shape, pane] of Object.entries(PANES)) {
                    const { layout } = fitMap(graph, mode, pane);
                    const { region, reportRow } = layout.gaps;
                    expect(region).toBeGreaterThan(reportRow * 1.5);
                    const tooNear: string[] = [];
                    for (const [upper, p] of layout.nodes) {
                        const lead = leadOf.get(upper);
                        // A lead's own row of single reports is what the next card can be taken for.
                        if (lead === undefined || [...leadOf.values()].includes(upper)) continue;
                        for (const [lower, q] of layout.nodes) {
                            const under = Math.abs(p.x - q.x) < NODE_W && q.y >= bottom(p);
                            if (under && leadOf.get(lower) !== lead && q.y - bottom(p) < region - 1e-6) tooNear.push(`${lower} under ${upper}`);
                        }
                    }
                    expect(tooNear, `${name}, ${mode}, ${shape}`).toEqual([]);
                }
            }
        }
    });
});

describe("an agent more or less", () => {
    it("keeps the picture on show while it is about as good, and still fits it whole", () => {
        for (const mode of MODES) {
            for (const [shape, pane] of Object.entries(PANES)) {
                let held = fitMap(realFleet(), mode, pane).form;
                // Thirty agents start, a few at a time, then most of them stop again.
                for (const more of [4, 8, 12, 16, 20, 25, 30, 22, 14, 6]) {
                    const g = realFleet(more);
                    const now = fitMap(g, mode, pane, undefined, held);
                    const best = fitMap(g, mode, pane);
                    if (now.form.compact === best.form.compact) expect(now.k, `${mode}, ${shape}, ${more} more`).toBeGreaterThanOrEqual(best.k * 0.93);
                    expect(fitScale(now.layout, pane)).toBeCloseTo(now.k);
                    held = now.form;
                }
            }
        }
    });

    it("moves no other card for an agent that takes a free place at the end", () => {
        const before = fitMap(bigLead(0, 0, 10), "seat", PANES.wide);
        const after = fitMap(bigLead(0, 0, 11), "seat", PANES.wide, undefined, before.form);
        for (const [key, p] of before.layout.nodes) expect(after.layout.nodes.get(key)).toEqual(p);
    });
});

describe("the gaps close as the map is zoomed in", () => {
    it("keeps the full gaps in the fitted view, and closes every gap by the same share, no further than the least", () => {
        const full = gapsAt(1);
        expect(gapsAt()).toBe(full);
        expect(gapsAt(9)).toEqual(gapsAt(MAX_SPREAD));
        const half = gapsAt(0.5);
        for (const gap of ["x", "level", "reportRow", "pad", "region", "frame", "side"] as const) {
            expect(half[gap]).toBeCloseTo(full[gap] / 2);
        }
        const least = gapsAt(0.01);
        expect(least).toEqual(gapsAt(MIN_SPREAD));
        // A container's frame on each side still fits between two nodes of a row, as it does at the full gaps.
        for (const g of [full, half, least]) expect(g.x).toBeGreaterThanOrEqual(g.frame * 2);
    });

    /** The column each card stands in, counted from the left of its host's group. */
    const columns = (l: AtlasLayout, graph: AtlasGraph) => {
        const left = new Map(graph.regions.flatMap((r) => r.shown.map((a) => [a.key, l.regions.find((b) => b.key === r.key)?.x ?? l.gaps.pad] as const)));
        return Object.fromEntries([...l.nodes].map(([key, p]) => [key, Math.round(((p.x - left.get(key)!) / (NODE_W + l.gaps.x)) * 10) / 10]));
    };

    it("keeps the picture: every card in its column of its host, every lead over its reports, and the map only smaller", () => {
        for (const graph of [realFleet(), bigLead(25, 6), bigLead(12, 2, 9)]) {
            for (const mode of MODES) {
                for (const pane of Object.values(PANES)) {
                    const { form, layout: full } = fitMap(graph, mode, pane);
                    for (const share of [0.8, 0.5]) {
                        const closed = formMap(graph, mode, form, undefined, form.spread * share);
                        expectSound(closed, graph);
                        expect(closed.width).toBeLessThanOrEqual(full.width);
                        expect(closed.height).toBeLessThanOrEqual(full.height);
                        expect(new Set(closed.wrapped)).toEqual(new Set(full.wrapped));
                        expect(columns(closed, graph)).toEqual(columns(full, graph));
                    }
                }
            }
        }
    });

    it("is the fitted picture itself at the gaps it was fitted with", () => {
        const { form, layout } = fitMap(realFleet(), "machine", PANES.tall);
        expect(formMap(realFleet(), "machine", form)).toEqual(layout);
    });
});

describe("a small map in a pane with room to spare", () => {
    const few = () => bigLead(4, 0);

    it("opens its gaps to take the room, its cards as large as they get and all of it in the pane", () => {
        for (const mode of MODES) {
            for (const pane of [PANES.wide, PANES.tall]) {
                const { form, layout, k } = fitMap(few(), mode, pane);
                const full = formMap(few(), mode, { ...form, spread: 1 });
                expect(k).toBe(FIT_MAX_K);
                expect(form.spread).toBeGreaterThan(1);
                expect(layout.width * layout.height).toBeGreaterThan(full.width * full.height);
                expect(layout.width * k).toBeLessThanOrEqual(pane.w - FIT_MARGIN * 2);
                expect(layout.height * k).toBeLessThanOrEqual(pane.h - FIT_MARGIN * 2);
                expectSound(layout, few());
            }
        }
    });

    // Judged at its opened gaps, the picture on show would look too large to keep and every agent that came would lay it out anew.
    it("keeps its picture when one agent more comes", () => {
        const { form } = fitMap(few(), "machine", PANES.wide);
        expect(fitMap(bigLead(5, 0), "machine", PANES.wide, undefined, form).form.cols).toBe(form.cols);
    });
});

describe("whether whole cards fit", () => {
    const tall = (graph: AtlasGraph) => new Map(graph.regions.flatMap((r) => r.shown).map((a) => [a.key, nodeHeight(3)]));

    it("is never answered by the compact cards that would", () => {
        const graph = bigLead(0, 0, 15);
        const pane = { w: 512, h: 304 };
        expect(fitMap(graph, "machine", pane, tall(graph))).toMatchObject({ form: { compact: true } });
        expect(fitMap(graph, "machine", pane, tall(graph)).k).toBeGreaterThan(0.8);
        expect(wholeCardsFit(graph, "machine", pane, tall(graph), 0.8)).toBe(false);
        expect(wholeCardsFit(graph, "machine", pane, new Map(), MIN_READABLE_K)).toBe(true);
    });

    it("gives the same map after the question as without it", () => {
        for (const mode of MODES) {
            for (const pane of Object.values(PANES)) {
                const [asked, fresh] = [realFleet(), realFleet()];
                const heights = tall(asked);
                for (const atLeast of [0.9, MIN_READABLE_K, 0.3]) wholeCardsFit(asked, mode, pane, heights, atLeast);
                expect(fitMap(asked, mode, pane, heights)).toEqual(fitMap(fresh, mode, pane, tall(fresh)));
                expect(fitMap(asked, mode, pane)).toEqual(fitMap(fresh, mode, pane));
            }
        }
    });
});

describe("nodes that list tasks are taller", () => {
    const graph = () =>
        buildAtlasGraph([machine("a")], [agent("boss", "a"), agent("w1", "a", "boss"), agent("w2", "a", "boss"), agent("solo", "a"), agent("solo2", "a")]);
    const pane: PaneShape = { w: 900, h: 600 };

    it("is a node's height with a gap and a line for each task, and the usual one with none", () => {
        expect(nodeHeight(0)).toBe(NODE_H);
        expect(nodeHeight(1)).toBe(NODE_H + TASKS_GAP + TASK_LINE_H + TASKS_PAD_BOTTOM);
        expect(nodeHeight(4)).toBe(NODE_H + TASKS_GAP + 4 * TASK_LINE_H + TASKS_PAD_BOTTOM);
    });

    it("keeps a taller node's height on its place, and none on the others", () => {
        const l = fitMap(graph(), "machine", pane, new Map([["a/w1", nodeHeight(3)]])).layout;
        expect(l.nodes.get("a/w1")!.h).toBe(nodeHeight(3));
        expect(l.nodes.get("a/w2")!.h).toBeUndefined();
    });

    it("starts the reports a gap under the lead's own bottom, however tall it is", () => {
        const l = fitMap(graph(), "machine", pane, new Map([["a/boss", nodeHeight(3)]])).layout;
        expect(l.nodes.get("a/w1")!.y - bottom(l.nodes.get("a/boss")!)).toBeCloseTo(l.gaps.level);
    });

    it("leaves no two nodes overlapping, zoomed in or not", () => {
        const heights = new Map([
            ["a/solo", nodeHeight(2)],
            ["a/w2", nodeHeight(4)],
        ]);
        for (const mode of MODES) {
            const { form, layout } = fitMap(graph(), mode, pane, heights);
            expectSound(layout, graph());
            const closed = formMap(graph(), mode, form, heights, 0.5);
            expectSound(closed, graph());
            expect(closed.nodes.get("a/w2")!.h).toBe(nodeHeight(4));
        }
    });
});
