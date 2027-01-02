// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { buildAtlasGraph, type AtlasAgent, type AtlasMachine, type AtlasState } from "./atlas-graph";
import { elsewhereOf } from "./atlas-links";

const machine = (key: string): AtlasMachine => ({ key, title: key, badge: "LAN", platform: null, stale: false, seenAtMs: null });

function agent(name: string, m: string, lead?: string, over: Partial<AtlasAgent> = {}): AtlasAgent {
    // As an agent of another computer names its lead: by name, with an id that no agent here has.
    const seat = lead ? { role: "worker", qualifier: null, lead: { id: `elsewhere:${lead}`, name: lead }, area: null } : null;
    return { key: `${m}/${name}`, name, machine: m, state: "idle" as AtlasState, agentId: `id-${m}-${name}`, seat, ...over } as AtlasAgent;
}

const of = (agents: AtlasAgent[], machines = ["a", "b", "c"]) => elsewhereOf(buildAtlasGraph(machines.map(machine), agents));

describe("who reports to whom on another computer", () => {
    it("is said for a report whose lead is in another section, and counted for the lead; never within one", () => {
        const links = of([agent("Rowan", "a"), agent("Ida", "a", "Rowan"), agent("Wim", "b", "Rowan"), agent("Bo", "c", "Rowan"), agent("Cy", "c", "Bo")]);
        expect([...links.lead]).toEqual([
            ["b/Wim", { key: "a/Rowan", name: "Rowan" }],
            ["c/Bo", { key: "a/Rowan", name: "Rowan" }],
        ]);
        expect([...links.reports]).toEqual([["a/Rowan", 2]]);
        expect(links.lines.get("a/Rowan")).toHaveLength(2);
        expect(links.lines.has("a/Ida")).toBe(false);
    });

    it("names a lead that is stopped, or on a computer that doesn't answer, with nowhere to go", () => {
        const links = of([agent("Rowan", "a", undefined, { state: "stopped" }), agent("Wim", "b", "Rowan"), agent("Bo", "b", "Sol@d")]);
        expect(links.lead.get("b/Wim")).toEqual({ key: null, name: "Rowan" });
        expect(links.lead.get("b/Bo")).toEqual({ key: null, name: "Sol" });
        expect(links.reports.size).toBe(0);
        expect(links.lines.size).toBe(0);
    });

    it("goes to the right one of two agents with one name, and to neither when it can't tell", () => {
        const two = [agent("Rowan", "a"), agent("Rowan", "b")];
        expect(of([...two, agent("Wim", "c", "Rowan@b")]).lead.get("c/Wim")).toEqual({ key: "b/Rowan", name: "Rowan" });
        expect(of([...two, agent("Wim", "c", "Rowan")]).lead.get("c/Wim")).toEqual({ key: null, name: "Rowan" });
        // Its own computer's is meant by a bare name: they share a section, and a line there says it.
        expect(of([...two, agent("Wim", "b", "Rowan")]).lead.size).toBe(0);
    });

    it("says nothing for an agent that reports to the person", () => {
        expect(of([agent("Rowan", "a", undefined, { seat: { role: "leader", qualifier: null, lead: null, area: null } as AtlasAgent["seat"] })]).lead.size).toBe(0);
    });
});
