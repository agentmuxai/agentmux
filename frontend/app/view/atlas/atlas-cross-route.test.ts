// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { expect, it } from "vitest";
import { crossRoutes, type Box } from "./atlas-cross-route";
import { buildAtlasGraph, type AtlasAgent, type AtlasMachine } from "./atlas-graph";
import { fitMap, formMap, NODE_H, NODE_W, type PaneShape } from "./atlas-layout";

const machine = (key: string): AtlasMachine => ({ key, title: key, badge: "LAN", platform: null, stale: false, seenAtMs: null });
const agent = (name: string, m: string, lead?: string) =>
    ({
        key: `${m}/${name}`,
        name,
        machine: m,
        state: "idle",
        agentId: `id-${name}`,
        seat: lead ? { role: "worker", qualifier: null, lead: { id: `id-${lead}`, name: lead }, area: null } : null,
    }) as AtlasAgent;

/** One lead on the first of `hosts` computers, with two or three reports on each other one, which lead the rest there. */
function fleet(hosts: number, each: number) {
    const keys = Array.from({ length: hosts }, (_, i) => `h${i}`);
    const agents = [agent("top", "h0")];
    keys.forEach((m, i) => {
        for (let j = 0; j < each + (i % 3); j++) agents.push(agent(`${m}-${j}`, m, j < 2 + (i % 2) ? "top" : `${m}-0`));
    });
    return buildAtlasGraph(keys.map(machine), agents);
}

const inside = (b: Box, p: { x: number; y: number }, q: { x: number; y: number }) =>
    Math.max(p.x, q.x) > b.x && Math.min(p.x, q.x) < b.x + b.w && Math.max(p.y, q.y) > b.y && Math.min(p.y, q.y) < b.y + b.h;

// Over a card a line reads as that card's; over a strip it strikes out a computer's name; along an outline it is taken for it.
it("reaches every report on every other computer in right angles, over no card and no strip, whatever the pane and the zoom", () => {
    const panes: PaneShape[] = [{ w: 1500, h: 820 }, { w: 430, h: 820 }, { w: 900, h: 500 }];
    for (const graph of [fleet(3, 3), fleet(6, 4), fleet(9, 7)]) {
        for (const pane of panes) {
            const { form } = fitMap(graph, "machine", pane);
            for (const share of [1, 0.6, 0.4]) {
                const { nodes, frames, strip, gaps } = formMap(graph, "machine", form, undefined, form.spread * share);
                const cards = new Map([...nodes].map(([key, p]) => [key, { x: p.x, y: p.y, w: NODE_W, h: p.h ?? NODE_H }]));
                const to = graph.edges.filter((e) => e.from === "h0/top" && !e.to.startsWith("h0/")).map((e) => e.to);
                const routes = crossRoutes("h0/top", to, { cards, frames, strip, gaps });
                expect([...routes.keys()].sort()).toEqual([...to].sort());
                for (const [key, pts] of routes) {
                    for (let i = 1; i < pts.length; i++) {
                        const [p, q] = [pts[i - 1], pts[i]];
                        expect(p.x === q.x || p.y === q.y).toBe(true);
                        for (const [card, box] of cards) expect(inside(box, p, q), `${key} over ${card}`).toBe(false);
                        for (const f of frames) expect(inside({ ...f, h: strip }, p, q), `${key} over the strip of ${f.key}`).toBe(false);
                    }
                }
            }
        }
    }
});

it("has no line for a report that is not on the map", () => {
    expect(crossRoutes("a", ["b"], { cards: new Map([["a", { x: 0, y: 0, w: 1, h: 1 }]]), frames: [], strip: 24, gaps: fitMap(fleet(1, 1), "machine", { w: 0, h: 0 }).layout.gaps }).size).toBe(0);
});
