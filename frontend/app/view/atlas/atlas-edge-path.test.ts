// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { buildAtlasGraph, type AtlasAgent, type AtlasMachine } from "./atlas-graph";
import { edgePoints, type Pt } from "./atlas-edge-path";
import { GAP_Y, fitMap, gapsAt, NODE_H, NODE_W, type PaneShape } from "./atlas-layout";

const machine = (key: string): AtlasMachine => ({ key, title: key, badge: "LAN", platform: null, stale: false, seenAtMs: null });
function agent(name: string, lead?: string): AtlasAgent {
    return {
        key: `m/${name}`,
        name,
        provider: null,
        state: "idle",
        line: null,
        machine: "m",
        agentId: `id-${name}`,
        seat: lead ? { role: "worker", qualifier: null, lead: { id: `id-${lead}`, name: lead }, area: null } : null,
        contextTokens: null,
        currentTool: null,
        blockId: null,
        runtimeId: null,
        remote: false,
    } as unknown as AtlasAgent;
}

describe("a line to a report", () => {
    const lead: Pt = { x: 400, y: 0 };
    const squareOnly = (pts: readonly Pt[]) => pts.slice(1).every((p, i) => p.x === pts[i].x || p.y === pts[i].y);

    it("goes down, along the middle of the gap under the lead, and down to one on the next row", () => {
        const pts = edgePoints(lead, { x: 100, y: NODE_H + GAP_Y });
        expect(pts).toEqual([
            { x: 400 + NODE_W / 2, y: NODE_H },
            { x: 400 + NODE_W / 2, y: NODE_H + GAP_Y / 2 },
            { x: 100 + NODE_W / 2, y: NODE_H + GAP_Y / 2 },
            { x: 100 + NODE_W / 2, y: NODE_H + GAP_Y },
        ]);
        expect(edgePoints(lead, { x: 400, y: NODE_H + GAP_Y })).toHaveLength(2);
    });

    // Outside the section's outline it would read as a line to another computer.
    it("goes down beside the column of one on a later row, between the card and the section's outline", () => {
        for (const spread of [1, 0.4, 2]) {
            const gaps = gapsAt(spread);
            const to: Pt = { x: 300, y: NODE_H + gaps.level + 3 * NODE_H };
            const pts = edgePoints(lead, to, true, gaps);
            expect(squareOnly(pts)).toBe(true);
            expect(pts.at(-1)).toEqual({ x: to.x, y: to.y + NODE_H / 2 });
            const rail = pts.at(-2)!.x;
            expect(rail).toBeLessThan(to.x);
            expect(rail).toBeGreaterThan(to.x - gaps.side);
        }
    });
});

/** Every point along a polyline, every 2 px. */
function along(route: readonly Pt[]): Pt[] {
    const out: Pt[] = [];
    for (let i = 1; i < route.length; i++) {
        const a = route[i - 1];
        const b = route[i];
        const n = Math.max(1, Math.ceil(Math.hypot(b.x - a.x, b.y - a.y) / 2));
        for (let k = 0; k <= n; k++) out.push({ x: a.x + ((b.x - a.x) * k) / n, y: a.y + ((b.y - a.y) * k) / n });
    }
    return out;
}

describe("a line up in one column", () => {
    it("runs up at the right of both cards, clear of the line down between them", () => {
        const upper: Pt = { x: 100, y: 0 };
        const lower: Pt = { x: 100, y: NODE_H + GAP_Y };
        const route = edgePoints(lower, upper);
        expect(route[0]).toEqual({ x: lower.x + NODE_W, y: lower.y + NODE_H / 2 });
        expect(route.at(-1)).toEqual({ x: upper.x + NODE_W, y: upper.y + NODE_H / 2 });
        for (const p of along(route)) expect(p.x).toBeGreaterThanOrEqual(upper.x + NODE_W);
    });
});

describe("the lines of a wrapped fleet", () => {
    const wideLeaders = () => {
        const agents: AtlasAgent[] = [agent("agentx"), agent("agenty")];
        for (let i = 0; i < 5; i++) agents.push(agent(`x${i}`, "agentx"));
        for (let i = 0; i < 9; i++) agents.push(agent(`y${i}`, "agenty"));
        // Some of the reports lead others, and one of those as well.
        for (let i = 0; i < 4; i++) agents.push(agent(`z${i}`, `y${i % 2}`), agent(`q${i}`, "z1"));
        return buildAtlasGraph([machine("m")], agents);
    };
    const panes: PaneShape[] = [
        { w: 640, h: 1700 },
        { w: 640, h: 640 },
        { w: 1000, h: 1000 },
    ];

    it("cross no card, in either layout, in any of the panes", () => {
        const g = wideLeaders();
        for (const mode of ["machine", "seat"] as const) {
            for (const pane of panes) {
                const l = fitMap(g, mode, pane).layout;
                let wrappedSeen = 0;
                const crossed = new Set<string>();
                for (const e of g.edges) {
                    const from = l.nodes.get(e.from);
                    const to = l.nodes.get(e.to);
                    if (!from || !to) continue;
                    const wrapped = l.wrapped.get(e.to) === e.from;
                    const route = edgePoints(from, to, wrapped, l.gaps, wrapped && l.atRight.has(e.to));
                    if (wrapped) wrappedSeen++;
                    for (const p of along(route)) {
                        for (const [key, n] of l.nodes) {
                            const inside = p.x > n.x + 1 && p.x < n.x + NODE_W - 1 && p.y > n.y + 1 && p.y < n.y + NODE_H - 1;
                            if (inside) crossed.add(`${e.from}→${e.to} crosses ${key}`);
                        }
                    }
                }
                expect([...crossed]).toEqual([]);
                // The narrow panes do wrap, so this tests something.
                if (pane.w === 640) expect(wrappedSeen).toBeGreaterThan(0);
            }
        }
    });
});

// On one upright the lower lead's line goes on into the other's, and that one's reports read as the lower lead's.
it("never draws the lines of two leads down one upright, where a lead's reports stand over more of its own lead's", () => {
    const agents = [agent("top")];
    for (let i = 0; i < 9; i++) agents.push(agent(`t${i}`, "top"));
    for (let i = 0; i < 12; i++) agents.push(agent(`r${i}`, `t${i % 3}`));
    const g = buildAtlasGraph([machine("m")], agents);
    let right = 0;
    for (const mode of ["machine", "seat"] as const) {
        for (const pane of [{ w: 430, h: 900 }, { w: 640, h: 900 }, { w: 900, h: 700 }]) {
            const l = fitMap(g, mode, pane).layout;
            right += l.atRight.size;
            const uprights = g.edges.flatMap((e) => {
                const pts = edgePoints(l.nodes.get(e.from)!, l.nodes.get(e.to)!, l.wrapped.get(e.to) === e.from, l.gaps, l.atRight.has(e.to));
                return pts.slice(1).flatMap((p, i) => (p.x === pts[i].x ? [{ lead: e.from, x: p.x, y1: pts[i].y, y2: p.y }] : []));
            });
            const shared = uprights.filter((a) => uprights.some((b) => a.lead !== b.lead && a.x === b.x && a.y1 < b.y2 && b.y1 < a.y2));
            expect(shared, `${mode} ${pane.w}`).toEqual([]);
        }
    }
    expect(right).toBeGreaterThan(0);
});

describe("which reports the layout says it wrapped", () => {
    const g = () => {
        const agents: AtlasAgent[] = [agent("agenty")];
        for (let i = 0; i < 9; i++) agents.push(agent(`y${i}`, "agenty"));
        return buildAtlasGraph([machine("m")], agents);
    };

    it("names only reports on a later row than the one under their lead, with their lead", () => {
        const l = fitMap(g(), "machine", { w: 340, h: 1700 }).layout;
        expect(l.wrapped.size).toBeGreaterThan(0);
        const lead = l.nodes.get("m/agenty")!;
        for (const [report, leadKey] of l.wrapped) {
            expect(leadKey).toBe("m/agenty");
            expect(l.nodes.get(report)!.y).toBeGreaterThan(lead.y + NODE_H + GAP_Y + 1);
        }
    });

    it("is empty when every lead's reports stand in one row", () => {
        expect(fitMap(g(), "machine", { w: 4000, h: 1500 }).layout.wrapped.size).toBe(0);
    });
});
