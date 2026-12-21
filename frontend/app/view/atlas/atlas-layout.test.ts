// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { buildAtlasGraph, type AtlasAgent, type AtlasExtras, type AtlasMachine } from "./atlas-graph";
import {
    FIT_MAX_K,
    fitScale,
    gapsAt,
    layoutAtlas,
    layoutBySeat,
    MIN_READABLE_K,
    MIN_SPREAD,
    NODE_H,
    NODE_W,
    nodeHeight,
    TASK_LINE_H,
    TASKS_GAP,
    TASKS_PAD_BOTTOM,
    ROW_MAX_W,
    type AtlasLayout,
    type PaneShape,
} from "./atlas-layout";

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

const overlap = (a: { x: number; y: number }, b: { x: number; y: number }) =>
    Math.abs(a.x - b.x) < NODE_W && Math.abs(a.y - b.y) < NODE_H;

describe("layoutAtlas", () => {
    it("lays out nothing for no agents, and one agent for one", () => {
        expect(layoutAtlas(buildAtlasGraph([machine("a")], []))).toMatchObject({ width: 0, height: 0 });
        const one = layoutAtlas(buildAtlasGraph([machine("a")], [agent("x", "a")]));
        expect(one.nodes.size).toBe(1);
        expect(one.regions).toHaveLength(1);
        expect(one.width).toBeGreaterThan(0);
    });

    it("puts a lead above its reports and centres it over them", () => {
        const l = layoutAtlas(
            buildAtlasGraph([machine("a")], [agent("boss", "a"), agent("w1", "a", "boss"), agent("w2", "a", "boss")])
        );
        const boss = l.nodes.get("a/boss")!;
        const w1 = l.nodes.get("a/w1")!;
        const w2 = l.nodes.get("a/w2")!;
        expect(w1.y).toBeGreaterThan(boss.y);
        expect(w1.y).toBe(w2.y);
        expect(boss.x).toBeCloseTo((w1.x + w2.x) / 2);
    });

    it("ends a host's group at its lowest node, with a lead and its reports alone or a grid under them, and leaves the map's margin round it", () => {
        const tree = [agent("boss", "a"), agent("w1", "a", "boss"), agent("w2", "a", "boss")];
        const under = (l: AtlasLayout) => {
            const [box] = l.regions;
            return box.y + box.h - Math.max(...[...l.nodes.values()].map((p) => p.y + NODE_H));
        };
        const alone = layoutAtlas(buildAtlasGraph([machine("a")], tree));
        const withGrid = layoutAtlas(buildAtlasGraph([machine("a")], [...tree, agent("solo", "a")]));
        expect(under(alone)).toBe(0);
        expect(under(withGrid)).toBe(0);
        // The map's margin: room for a container's frame and a host's ring at its edge.
        const pad = gapsAt().pad;
        expect(Math.min(...[...alone.nodes.values()].map((p) => p.x))).toBe(pad);
        expect(Math.min(...[...alone.nodes.values()].map((p) => p.y))).toBe(pad);
        expect(alone.height).toBe(Math.max(...[...alone.nodes.values()].map((p) => p.y + NODE_H)) + pad);
    });

    it("puts agents with no lead and no reports in a grid below the trees, and no two nodes overlap", () => {
        const agents = [agent("boss", "a"), agent("w", "a", "boss")];
        for (let i = 0; i < 12; i++) agents.push(agent(`solo${i}`, "a"));
        const l = layoutAtlas(buildAtlasGraph([machine("a")], agents));
        const tree = l.nodes.get("a/w")!;
        expect(l.nodes.get("a/solo0")!.y).toBeGreaterThan(tree.y);
        const all = [...l.nodes.values()];
        for (let i = 0; i < all.length; i++)
            for (let j = i + 1; j < all.length; j++) expect(overlap(all[i], all[j])).toBe(false);
    });

    it("gives the same layout for the same agents", () => {
        const agents = [agent("boss", "a"), agent("w1", "a", "boss"), agent("solo", "a")];
        const g = buildAtlasGraph([machine("a")], agents);
        expect(layoutAtlas(g)).toEqual(layoutAtlas(buildAtlasGraph([machine("a")], agents)));
    });

    it("wraps regions to a new row and keeps every node inside its region", () => {
        const machines = ["a", "b", "c", "d", "e"].map(machine);
        const agents = machines.flatMap((m) => ["p", "q", "r", "s", "t"].map((n) => agent(n, m.key)));
        const l = layoutAtlas(buildAtlasGraph(machines, agents));
        expect(l.width).toBeLessThanOrEqual(ROW_MAX_W);
        expect(new Set(l.regions.map((r) => r.y)).size).toBeGreaterThan(1);
        for (const region of l.regions) {
            const own = [...l.nodes].filter(([k]) => k.startsWith(`${region.key}/`));
            for (const [, p] of own) {
                expect(p.x).toBeGreaterThanOrEqual(region.x);
                expect(p.x + NODE_W).toBeLessThanOrEqual(region.x + region.w);
                expect(p.y).toBeGreaterThanOrEqual(region.y);
                expect(p.y + NODE_H).toBeLessThanOrEqual(region.y + region.h);
            }
        }
    });

    it("gives a host of only stopped agents no room: they are not drawn, and the stopped chip lists them", () => {
        const l = layoutAtlas(
            buildAtlasGraph(
                [machine("a"), machine("b")],
                [agent("x", "a"), agent("y", "a", undefined, "stopped"), agent("z", "b", undefined, "stopped")]
            )
        );
        const [a, b] = l.regions;
        expect(a.h).toBe(NODE_H);
        expect(b).toMatchObject({ w: 0, h: 0 });
        expect(l.nodes.size).toBe(1);
        expect(l.width).toBe(a.w + gapsAt().pad * 2);
    });

    it("keeps agents in a lead cycle, not lost", () => {
        const a = agent("a1", "m", "a2");
        const b = agent("a2", "m", "a1");
        const l = layoutAtlas({
            regions: [{ ...machine("m"), shown: [a, b], folded: [], orphans: [] }],
            edges: [
                { from: "m/a2", to: "m/a1", kind: "lead" },
                { from: "m/a1", to: "m/a2", kind: "lead" },
            ],
            alsoEdges: [],
        });
        expect(l.nodes.size).toBe(2);
    });
});

describe("what is not an agent", () => {
    const extras: AtlasExtras = {
        orphans: [{ key: "container:c1", machine: "a", name: "c1", state: "running", image: "i:1", sinceMs: 0 }],
    };
    const agents = [agent("boss", "a"), agent("w1", "a", "boss"), agent("x", "a"), agent("y", "b")];
    const graph = () => buildAtlasGraph([machine("a"), machine("b")], agents, extras);
    const noOverlap = (l: ReturnType<typeof layoutAtlas>) => {
        const placed = [...l.nodes.values()];
        for (let i = 0; i < placed.length; i++) {
            for (let j = i + 1; j < placed.length; j++) expect(overlap(placed[i], placed[j])).toBe(false);
        }
    };

    it("stands a container no agent uses with its machine's agents, in that machine's region", () => {
        const l = layoutAtlas(graph());
        expect(l.regions.map((r) => r.key)).toEqual(["a", "b"]);
        expect(l.nodes.size).toBe(agents.length + 1);
        const box = l.regions[0];
        const p = l.nodes.get("container:c1")!;
        expect(p.x >= box.x && p.x + NODE_W <= box.x + box.w && p.y >= box.y && p.y + NODE_H <= box.y + box.h).toBe(true);
        noOverlap(l);
    });

    it("stands it with the agents that have no lead in the By seat layout", () => {
        const l = layoutBySeat(graph());
        expect(l.regions).toEqual([]);
        expect(l.nodes.size).toBe(agents.length + 1);
        noOverlap(l);
    });
});

/** A fleet like the operator's: five machines and about 35 agents, a lead with reports on the biggest. */
function fleet(extra: { machine?: string; name?: string } = {}) {
    const machines = ["narko", "area54", "starpower", "charlie", "laptop"].map(machine);
    const agents: AtlasAgent[] = [agent("agentx", "narko"), agent("agenty", "narko")];
    for (let i = 0; i < 4; i++) agents.push(agent(`w${i}`, "narko", i % 2 ? "agentx" : "agenty"));
    for (let i = 0; i < 6; i++) agents.push(agent(`n${i}`, "narko"));
    const counts: Record<string, number> = { area54: 6, starpower: 5, charlie: 5, laptop: 6 };
    for (const [m, n] of Object.entries(counts)) for (let i = 0; i < n; i++) agents.push(agent(`${m}${i}`, m));
    if (extra.name) agents.push(agent(extra.name, extra.machine ?? "laptop"));
    return buildAtlasGraph(machines, agents);
}

/** The scale the fitted view shows a layout at, and the share of the pane its map then covers. */
function shown(l: { width: number; height: number }, pane: PaneShape) {
    const k = Math.max(MIN_READABLE_K, Math.min(FIT_MAX_K, fitScale(l, pane)));
    return { k, cover: (Math.min(l.width * k, pane.w) * Math.min(l.height * k, pane.h)) / (pane.w * pane.h) };
}

describe("layoutAtlas for a pane", () => {
    const panes: Record<string, PaneShape> = {
        tall: { w: 640, h: 1700 },
        square: { w: 1000, h: 1000 },
        wide: { w: 1600, h: 700 },
    };

    it("lays out an empty fleet in a pane without throwing", () => {
        const pane = panes.tall;
        expect(layoutAtlas(buildAtlasGraph([], []), pane)).toMatchObject({ width: 0, height: 0 });
    });

    it("fills a tall, a square and a wide pane with cards a person can read", () => {
        const g = fleet();
        for (const [name, pane] of Object.entries(panes)) {
            const l = layoutAtlas(g, pane);
            const s = shown(l, pane);
            expect(s.k, `${name}: scale`).toBeGreaterThanOrEqual(MIN_READABLE_K);
            // Without a box round each host (its title strip, padding and least width), the same cards take less of the map.
            expect(s.cover, `${name}: share of the pane`).toBeGreaterThan(0.5);
        }
    });

    it("covers far more of a tall pane than the fixed-width layout did", () => {
        const g = fleet();
        const before = shown(layoutAtlas(g), panes.tall).cover;
        const after = shown(layoutAtlas(g, panes.tall), panes.tall).cover;
        expect(after).toBeGreaterThan(before * 1.5);
    });

    it("forms a taller picture for a tall pane than for a wide one, from the same agents", () => {
        const g = fleet();
        const tall = layoutAtlas(g, panes.tall);
        const wide = layoutAtlas(g, panes.wide);
        expect(tall.height / tall.width).toBeGreaterThan(wide.height / wide.width);
    });

    it("keeps the machines in their order, with no two nodes overlapping, in every pane", () => {
        const g = fleet();
        for (const pane of Object.values(panes)) {
            const l = layoutAtlas(g, pane);
            expect(l.regions.map((r) => r.key)).toEqual(g.regions.map((r) => r.key));
            const all = [...l.nodes.values()];
            for (let i = 0; i < all.length; i++)
                for (let j = i + 1; j < all.length; j++) expect(overlap(all[i], all[j])).toBe(false);
        }
    });

    it("moves no machine when an agent joins a box that has a free grid slot, or when an agent's state changes", () => {
        const base = fleet({ name: "extra0" });
        const more = fleet({ name: "extra0" });
        // The same fleet again, one agent busy instead of idle, is the same picture.
        const busy = buildAtlasGraph(
            ["narko", "area54", "starpower", "charlie", "laptop"].map(machine),
            [...base.regions.flatMap((r) => r.shown)].map((a, i) => (i === 3 ? { ...a, state: "working" as const } : a))
        );
        for (const pane of Object.values(panes)) {
            const l = layoutAtlas(base, pane);
            expect(layoutAtlas(more, pane).regions).toEqual(l.regions);
            expect(layoutAtlas(busy, pane).regions).toEqual(l.regions);
        }
    });

    it("keeps the machines' order when an agent joins and a box grows", () => {
        const g = fleet();
        const grown = fleet({ machine: "narko", name: "newcomer" });
        for (const pane of Object.values(panes)) {
            expect(layoutAtlas(grown, pane).regions.map((r) => r.key)).toEqual(
                layoutAtlas(g, pane).regions.map((r) => r.key)
            );
        }
    });

    it("is the fixed layout when it has no pane to form for", () => {
        const g = fleet();
        expect(layoutAtlas(g, { w: 0, h: 0 }).regions).toEqual(layoutAtlas(g).regions);
    });
});

describe("layoutBySeat for a pane", () => {
    it("shapes the grid of agents with no lead to a tall and to a wide pane", () => {
        const g = fleet();
        const tall = layoutBySeat(g, { w: 640, h: 1700 });
        const wide = layoutBySeat(g, { w: 1600, h: 700 });
        expect(tall.height / tall.width).toBeGreaterThan(wide.height / wide.width);
        expect(shown(tall, { w: 640, h: 1700 }).k).toBeGreaterThanOrEqual(MIN_READABLE_K);
    });

    it("stands the agents with no lead in the columns that match the trees' width, not in a narrow tall grid (#47748)", () => {
        // Two leads with two reports each (trees four cards wide, nothing to wrap) and 42 agents with no lead, in a
        // 640 x 1700 pane.
        const agents: AtlasAgent[] = [agent("boss", "narko"), agent("chief", "narko")];
        for (let i = 0; i < 2; i++) agents.push(agent(`r${i}`, "narko", "boss"), agent(`s${i}`, "narko", "chief"));
        for (let i = 0; i < 42; i++) agents.push(agent(`loner${i}`, "narko"));
        const pane = { w: 640, h: 1700 };
        const l = layoutBySeat(buildAtlasGraph([machine("narko")], agents), pane);
        const columns = new Set([...l.nodes].filter(([key]) => key.includes("loner")).map(([, p]) => p.x));
        expect(columns.size).toBe(4);
        expect(shown(l, pane).k).toBeGreaterThanOrEqual(MIN_READABLE_K);
    });

    it("takes more than six columns in a wide pane when that lets the cards grow (#47793)", () => {
        // Two leads with two reports each and 51 agents with no lead, in a 1600 x 700 pane: six columns are 9 rows
        // tall and leave the right half empty, so the height sets the scale.
        const agents: AtlasAgent[] = [agent("boss", "narko"), agent("chief", "narko")];
        for (let i = 0; i < 2; i++) agents.push(agent(`r${i}`, "narko", "boss"), agent(`s${i}`, "narko", "chief"));
        for (let i = 0; i < 51; i++) agents.push(agent(`loner${i}`, "narko"));
        const pane = { w: 1600, h: 700 };
        const l = layoutBySeat(buildAtlasGraph([machine("narko")], agents), pane);
        const columns = new Set([...l.nodes].filter(([key]) => key.includes("loner")).map(([, p]) => p.x));
        expect(columns.size).toBeGreaterThan(6);
        // Bigger than the 0.89 the six-column cap left.
        expect(shown(l, pane).k).toBeGreaterThan(0.89);
    });
});


/**
 * A fleet like the one a Linux look check found clipped: one machine with two leaders that have 5 and 6 reports (its box is
 * about 1,400 px wide with every report in one row), and four smaller machines.
 */
function wideLeaderFleet(midLeads = false) {
    const machines = ["narko", "area54", "gamerlove", "starpower", "charlie"].map(machine);
    const agents: AtlasAgent[] = [agent("agentx", "narko"), agent("agenty", "narko")];
    for (let i = 0; i < 5; i++) agents.push(agent(`x${i}`, "narko", "agentx"));
    if (midLeads) {
        agents.push(agent("m1", "narko", "agenty"), agent("m2", "narko", "agenty"));
        for (let i = 0; i < 3; i++) agents.push(agent(`ya${i}`, "narko", "m1"));
        for (let i = 0; i < 4; i++) agents.push(agent(`yb${i}`, "narko", "m2"));
    } else {
        for (let i = 0; i < 6; i++) agents.push(agent(`y${i}`, "narko", "agenty"));
    }
    const counts: Record<string, number> = { area54: 10, gamerlove: 6, starpower: 4, charlie: 1 };
    for (const [m, n] of Object.entries(counts)) for (let i = 0; i < n; i++) agents.push(agent(`${m}${i}`, m));
    return buildAtlasGraph(machines, agents);
}

describe("layoutAtlas wraps a lead's reports for a pane", () => {
    const panes: Record<string, PaneShape> = {
        tall: { w: 640, h: 1700 },
        square: { w: 1000, h: 1000 },
        wide: { w: 1600, h: 700 },
    };

    it("fits a machine with wide leaders in a tall and a square pane at a readable card size", () => {
        const g = wideLeaderFleet();
        // Unwrapped, the machine's box alone is wider than either pane at the readable floor.
        expect(fitScale(layoutAtlas(g), panes.tall)).toBeLessThan(MIN_READABLE_K);
        for (const pane of [panes.tall, panes.square]) {
            const l = layoutAtlas(g, pane);
            expect(fitScale(l, pane)).toBeGreaterThanOrEqual(MIN_READABLE_K);
        }
    });

    it("does not stand a node on another, or outside its machine's box", () => {
        for (const g of [wideLeaderFleet(), wideLeaderFleet(true)]) {
            for (const pane of Object.values(panes)) {
                const l = layoutAtlas(g, pane);
                const placed = [...l.nodes.values()];
                for (let i = 0; i < placed.length; i++) {
                    for (let j = i + 1; j < placed.length; j++) expect(overlap(placed[i], placed[j])).toBe(false);
                }
                for (const region of l.regions) {
                    for (const [k, p] of l.nodes) {
                        if (!k.startsWith(`${region.key}/`)) continue;
                        expect(p.x + NODE_W).toBeLessThanOrEqual(region.x + region.w);
                        expect(p.y + NODE_H).toBeLessThanOrEqual(region.y + region.h);
                    }
                }
            }
        }
    });

    it("wraps a lead's reports under it, centred, and keeps a lead above every report", () => {
        const g = wideLeaderFleet();
        const l = layoutAtlas(g, panes.tall);
        const lead = l.nodes.get("narko/agenty")!;
        const reports = [0, 1, 2, 3, 4, 5].map((i) => l.nodes.get(`narko/y${i}`)!);
        expect(new Set(reports.map((r) => r.y)).size).toBeGreaterThan(1);
        for (const r of reports) expect(r.y).toBeGreaterThan(lead.y);
        const first = reports.filter((r) => r.y === Math.min(...reports.map((q) => q.y)));
        const left = Math.min(...first.map((r) => r.x));
        const right = Math.max(...first.map((r) => r.x)) + NODE_W;
        expect(lead.x + NODE_W / 2).toBeCloseTo((left + right) / 2, 5);
    });

    it("leaves a lead's reports in one row when the pane is wide enough for it", () => {
        const g = wideLeaderFleet();
        const l = layoutAtlas(g, { w: 3000, h: 1200 });
        const rows = new Set([0, 1, 2, 3, 4, 5].map((i) => l.nodes.get(`narko/y${i}`)!.y));
        expect(rows.size).toBe(1);
    });

    it("never wraps a lead whose reports lead others, only the reports with none", () => {
        const l = layoutAtlas(wideLeaderFleet(true), panes.tall);
        const m1 = l.nodes.get("narko/m1")!;
        const m2 = l.nodes.get("narko/m2")!;
        expect(m1.y).toBe(m2.y);
    });

    it("fits the By seat layout the same way", () => {
        const g = wideLeaderFleet();
        const l = layoutBySeat(g, panes.tall);
        expect(fitScale(l, panes.tall)).toBeGreaterThanOrEqual(MIN_READABLE_K);
    });
});

describe("the gaps close as the map is zoomed in", () => {
    const panes: PaneShape[] = [
        { w: 640, h: 1700 },
        { w: 1000, h: 1000 },
        { w: 1600, h: 700 },
    ];
    /**
     * The keys of the nodes of each row, top to bottom, each row left to right. With `perMachine`, the rows of each
     * machine's box on their own: two boxes side by side close their rows each at its own pace.
     */
    const rows = (l: AtlasLayout, perMachine: boolean): string[][] => {
        const byRow = new Map<string, { y: number; keys: string[] }>();
        for (const [key, p] of [...l.nodes].sort((a, b) => a[1].x - b[1].x)) {
            const box = perMachine ? key.split("/")[0].split(":")[0] : "";
            const row = byRow.get(`${box}@${p.y}`) ?? { y: p.y, keys: [] };
            row.keys.push(key);
            byRow.set(`${box}@${p.y}`, row);
        }
        return [...byRow]
            .sort((a, b) => a[0].split("@")[0].localeCompare(b[0].split("@")[0]) || a[1].y - b[1].y)
            .map(([, row]) => row.keys);
    };
    /** The machine boxes of each row of boxes, top to bottom, each row left to right. */
    const boxRows = (l: AtlasLayout): string[][] => {
        const byY = new Map<number, string[]>();
        for (const box of [...l.regions].sort((a, b) => a.x - b.x)) byY.set(box.y, [...(byY.get(box.y) ?? []), box.key]);
        return [...byY].sort((a, b) => a[0] - b[0]).map(([, keys]) => keys);
    };

    it("keeps the full gaps in the fitted view, and closes every gap by the same share, no further than the least", () => {
        const full = gapsAt(1);
        expect(gapsAt()).toBe(full);
        expect(gapsAt(1.6)).toBe(full);
        const half = gapsAt(0.5);
        for (const gap of ["x", "level", "reportRow", "pad", "region", "frame"] as const) {
            expect(half[gap]).toBeCloseTo(full[gap] / 2);
        }
        const least = gapsAt(0.01);
        expect(least).toEqual(gapsAt(MIN_SPREAD));
        // A container's frame on each side still fits between two nodes of a row, as it does at the full gaps.
        for (const g of [full, half, least]) expect(g.x).toBeGreaterThanOrEqual(g.frame * 2);
    });

    it("moves no card to another row or place in its row, and no machine to another row: the map is only smaller", () => {
        for (const graph of [fleet(), wideLeaderFleet(), wideLeaderFleet(true)]) {
            for (const pane of panes) {
                for (const layout of [layoutAtlas, layoutBySeat]) {
                    const full = layout(graph, pane);
                    const closed = layout(graph, pane, 0.5);
                    expect(rows(closed, layout === layoutAtlas)).toEqual(rows(full, layout === layoutAtlas));
                    expect(boxRows(closed)).toEqual(boxRows(full));
                    expect([...closed.wrapped]).toEqual([...full.wrapped]);
                    expect(closed.width).toBeLessThanOrEqual(full.width);
                    expect(closed.height).toBeLessThan(full.height);
                    expect(closed.gaps.spread).toBe(0.5);
                    expect(full.gaps.spread).toBe(1);
                }
            }
        }
    });

    it("stands no node on another and none outside its host's group, at any spread", () => {
        for (const spread of [0.8, 0.5, 0.1]) {
            for (const pane of panes) {
                const graph = wideLeaderFleet(true);
                const l = layoutAtlas(graph, pane, spread);
                const placed = [...l.nodes.values()];
                for (let i = 0; i < placed.length; i++) {
                    for (let j = i + 1; j < placed.length; j++) expect(overlap(placed[i], placed[j])).toBe(false);
                }
                for (const region of graph.regions) {
                    const box = l.regions.find((r) => r.key === region.key)!;
                    for (const a of region.shown) {
                        const p = l.nodes.get(a.key)!;
                        expect(p.x).toBeGreaterThanOrEqual(box.x);
                        expect(p.x + NODE_W).toBeLessThanOrEqual(box.x + box.w + 1e-6);
                        expect(p.y).toBeGreaterThanOrEqual(box.y);
                        expect(p.y + NODE_H).toBeLessThanOrEqual(box.y + box.h + 1e-6);
                    }
                }
            }
        }
    });

    it("is the fitted layout itself at a spread of 1 or more, and with no pane closes the fixed layout", () => {
        const graph = fleet();
        expect(layoutAtlas(graph, panes[0], 1)).toEqual(layoutAtlas(graph, panes[0]));
        expect(layoutBySeat(graph, panes[0], 2)).toEqual(layoutBySeat(graph, panes[0]));
        expect(layoutAtlas(graph, undefined, 0.5).height).toBeLessThan(layoutAtlas(graph).height);
        expect(boxRows(layoutAtlas(graph, undefined, 0.5))).toEqual(boxRows(layoutAtlas(graph)));
    });
});

describe("nodes that list tasks are taller", () => {
    const agents = () => [agent("boss", "a"), agent("w1", "a", "boss"), agent("w2", "a", "boss"), agent("solo", "a"), agent("solo2", "a")];
    const graph = () => buildAtlasGraph([machine("a")], agents());
    const pane: PaneShape = { w: 900, h: 600 };

    it("is a node's height with a gap and a line for each task, and the usual one with none", () => {
        expect(nodeHeight(0)).toBe(NODE_H);
        expect(nodeHeight(1)).toBe(NODE_H + TASKS_GAP + TASK_LINE_H + TASKS_PAD_BOTTOM);
        expect(nodeHeight(4)).toBe(NODE_H + TASKS_GAP + 4 * TASK_LINE_H + TASKS_PAD_BOTTOM);
    });

    it("is the same picture, to the pixel, when no node is taller", () => {
        for (const make of [layoutAtlas, layoutBySeat]) {
            const plain = make(graph(), pane);
            const same = make(graph(), pane, 1, new Map());
            expect([...same.nodes]).toEqual([...plain.nodes]);
            expect([same.width, same.height]).toEqual([plain.width, plain.height]);
            for (const p of plain.nodes.values()) expect(p.h).toBeUndefined();
        }
    });

    it("keeps a taller node's height on its place, and none on the others", () => {
        const l = layoutAtlas(graph(), pane, 1, new Map([["a/w1", nodeHeight(3)]]));
        expect(l.nodes.get("a/w1")!.h).toBe(nodeHeight(3));
        expect(l.nodes.get("a/w2")!.h).toBeUndefined();
    });

    it("starts the level under a row where its tallest node ends, and keeps a lead's reports in one row at one height", () => {
        const plain = layoutAtlas(graph(), pane);
        const tall = layoutAtlas(graph(), pane, 1, new Map([["a/boss", nodeHeight(3)]]));
        const gap = plain.nodes.get("a/w1")!.y - (plain.nodes.get("a/boss")!.y + NODE_H);
        // The reports stand a gap under the lead's own bottom, however tall it is.
        expect(tall.nodes.get("a/w1")!.y - (tall.nodes.get("a/boss")!.y + nodeHeight(3))).toBeCloseTo(gap);
        expect(tall.nodes.get("a/w1")!.y).toBe(tall.nodes.get("a/w2")!.y);
        expect(tall.height).toBeGreaterThan(plain.height);
    });

    it("takes a row of the grid as tall as its tallest node and leaves no two nodes overlapping", () => {
        const heights = new Map([
            ["a/solo", nodeHeight(2)],
            ["a/w2", nodeHeight(4)],
        ]);
        for (const make of [layoutAtlas, layoutBySeat]) {
            const l = make(graph(), pane, 1, heights);
            const placed = [...l.nodes];
            for (const [k, p] of placed) {
                expect(p.y + (p.h ?? NODE_H), k).toBeLessThanOrEqual(l.height);
                for (const [k2, q] of placed) {
                    if (k === k2) continue;
                    const apart = p.x + NODE_W <= q.x || q.x + NODE_W <= p.x || p.y + (p.h ?? NODE_H) <= q.y || q.y + (q.h ?? NODE_H) <= p.y;
                    expect(apart, `${k} and ${k2}`).toBe(true);
                }
            }
        }
    });

    it("keeps the height of a node when the gaps close as the map is zoomed in", () => {
        const l = layoutAtlas(graph(), pane, 0.5, new Map([["a/w1", nodeHeight(2)]]));
        expect(l.nodes.get("a/w1")!.h).toBe(nodeHeight(2));
    });
});
