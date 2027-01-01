// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Who reports to whom from one computer's section to another's (By machine). The map draws no line between two sections
 * at rest: the report's card says its lead ("↑ Rowan"), the lead's says how many it has elsewhere, and pointing at
 * either shows the lines.
 */

import { leadRef, type AtlasAgent, type AtlasEdge, type AtlasGraph } from "./atlas-graph";

/** An agent's lead that no line in its own section shows. */
export interface LeadElsewhere {
    name: string;
    /** The lead's node. Null when it is not on the map (stopped, or on a computer that doesn't answer), or when two there have its name. */
    key: string | null;
}

export interface Elsewhere {
    /** By the report's key. */
    lead: ReadonlyMap<string, LeadElsewhere>;
    /** How many reports a lead has in other sections, by the lead's key. */
    reports: ReadonlyMap<string, number>;
    /** The lines between two sections, each further lead's (`also_lead`) among them, by either end's key. */
    lines: ReadonlyMap<string, readonly AtlasEdge[]>;
}

/** Whether two say the same, so that what follows from them is not worked out again for every change of any agent. */
export function sameElsewhere(a: Elsewhere, b: Elsewhere): boolean {
    const text = (e: Elsewhere) => JSON.stringify([[...e.lead], [...e.lines].map(([key, lines]) => [key, lines.map((l) => [l.from, l.to, l.kind])])]);
    return a === b || text(a) === text(b);
}

export const NONE_ELSEWHERE: Elsewhere = { lead: new Map(), reports: new Map(), lines: new Map() };

export function elsewhereOf(graph: AtlasGraph): Elsewhere {
    const agents = new Map(graph.regions.flatMap((r) => r.shown).map((a) => [a.key, a] as const));
    const lead = new Map<string, LeadElsewhere>();
    const reports = new Map<string, number>();
    const lines = new Map<string, AtlasEdge[]>();
    const led = new Set<string>();
    const across = (e: AtlasEdge) => agents.get(e.from)?.machine !== agents.get(e.to)?.machine;
    for (const e of [...graph.edges, ...graph.alsoEdges]) {
        if (e.kind !== "also_lead") led.add(e.to);
        if (!across(e)) continue;
        for (const end of [e.from, e.to]) lines.set(end, [...(lines.get(end) ?? []), e]);
        if (e.kind === "also_lead") continue;
        lead.set(e.to, { key: e.from, name: agents.get(e.from)!.name });
        reports.set(e.from, (reports.get(e.from) ?? 0) + 1);
    }
    for (const a of agents.values()) {
        const name = led.has(a.key) ? null : leadNameOf(a);
        if (name) lead.set(a.key, { key: null, name });
    }
    return { lead, reports, lines };
}

/** The name of the agent a seat reports to, without its computer; null for one that reports to the person. */
function leadNameOf(agent: AtlasAgent): string | null {
    return (agent.seat?.lead?.name && leadRef(agent.seat.lead.name).name) || null;
}

/** The agents joined to `key` by any line, in its section or another, and `key` itself. */
export function linkedTo(graph: AtlasGraph, key: string): Set<string> {
    const out = new Set([key]);
    for (const e of [...graph.edges, ...graph.alsoEdges]) {
        if (e.from === key) out.add(e.to);
        if (e.to === key) out.add(e.from);
    }
    return out;
}
