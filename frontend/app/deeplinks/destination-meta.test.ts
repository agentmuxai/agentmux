// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { isPlanProblem, planDestination, type PanePlan } from "./destination-meta";
import { parseLink } from "./parse";

function plan(link: string, now = 7): PanePlan {
    const read = parseLink(link);
    if (read.ok === false) throw new Error(`${link}: ${read.code}`);
    const p = planDestination(read.link, now);
    if (isPlanProblem(p)) throw new Error(`${link}: ${p.text}`);
    return p;
}

describe("a link's place is the pane's own meta (R14)", () => {
    // Each row: the link, and the meta the pane's own opener (or a saved layout) holds for the same place.
    const rows: [string, Record<string, unknown>][] = [
        ["agentmux://settings/recording", { view: "settings", "settings:section": "recording" }],
        // openChat(null), then openChat(conversation): the conversation takes the place of a person's page.
        ["agentmux://people", { view: "people" }],
        ["agentmux://people/conversation/01J9ZK3QF0000000000000000A", { view: "people", "chat:conversation": "01J9ZK3QF0000000000000000A", "people:person": null }],
        // openSettingsAt("kanban", "work"): the board and its ask stamp.
        ["agentmux://settings/kanban?board=work", { view: "settings", "settings:section": "kanban", "settings:kanban-board": "work", "settings:kanban-ask": 7 }],
        // openSettingsAt("kanban"): forgets the board an earlier cog asked for.
        ["agentmux://settings/kanban", { view: "settings", "settings:section": "kanban", "settings:kanban-board": null, "settings:kanban-ask": null }],
        ["agentmux://settings/recording#recording.engine", { view: "settings", "settings:section": "recording", "settings:reveal": "recording.engine", "settings:reveal-ask": 7, "deeplink:claim": expect.any(Number) }],
        // openVault("cards").
        ["agentmux://vault/cards", { view: "vault", "vault:section": "cards" }],
        // openVault(undefined, "r1").
        ["agentmux://vault/request/r1", { view: "vault", "vault:request": "r1" }],
        // openConnectors("mcp").
        ["agentmux://connectors/mcp", { view: "connectors", "connectors:section": "mcp" }],
        // A card is on the Accounts list; the link claims the pane's focus (SPEC_DEEP_LINK_FOCUS step 6).
        ["agentmux://connectors/accounts#github", { view: "connectors", "connectors:section": "accounts", "connectors:card": "github", "deeplink:claim": expect.any(Number) }],
        // openMemory("personal", { agentId: "sorrel" }).
        ["agentmux://memory/personal?agent=sorrel", { view: "memory", "memory:section": "personal", "memory:agent": "sorrel", "deeplink:claim": expect.any(Number) }],
        // openKanbanTask({ number: 12 }).
        ["agentmux://kanban/task/12", { view: "kanban", "kanban:open": "12", "deeplink:claim": expect.any(Number) }],
        ["agentmux://kanban/board/work", { view: "kanban", "kanban:board": "work" }],
        // The Kanban's own ref for a board's task.
        ["agentmux://kanban/board/work/task/12", { view: "kanban", "kanban:open": "work#12", "deeplink:claim": expect.any(Number) }],
        // The Reviews pane is part of the Kanban: its link is an alias of the open-pull-requests place.
        ["agentmux://kanban/pulls", { view: "kanban", "kanban:waits": "open" }],
        ["agentmux://reviews", { view: "kanban", "kanban:waits": "open" }],
        ["agentmux://swarm/supervisor", { view: "swarm", "swarm:section": "supervisor", "deeplink:claim": expect.any(Number) }],
        ["agentmux://audit/agent/sorrel", { view: "audit", "audit:agent": "sorrel", "audit:section": "events" }],
        ["agentmux://audit/typed", { view: "audit", "audit:section": "typed" }],
        // The History pane is the Audit pane's Conversations section: its link is an alias.
        ["agentmux://history", { view: "audit", "audit:section": "conversations" }],
        // The Drone pane's Drones (default) and Runs sections, one run (or old job id), and the graph.
        ["agentmux://drone", { view: "drone", "drone:section": "drones" }],
        ["agentmux://drone/drones", { view: "drone", "drone:section": "drones" }],
        ["agentmux://drone/runs", { view: "drone", "drone:section": "runs" }],
        ["agentmux://drone/run/job-1", { view: "drone", "drone:section": "runs", "drone:job": "job-1", "deeplink:claim": expect.any(Number) }],
        ["agentmux://drone/graph/d-7", { view: "drone", "drone:section": "drones", "drone:open": "d-7" }],
        // The written-form aliases of Runs and one run (old job links).
        ["agentmux://drone/jobs", { view: "drone", "drone:section": "runs" }],
        ["agentmux://drone/job/job-1", { view: "drone", "drone:section": "runs", "drone:job": "job-1", "deeplink:claim": expect.any(Number) }],
        ["agentmux://jobs", { view: "drone", "drone:section": "runs" }],
        ["agentmux://job/job-1", { view: "drone", "drone:section": "runs", "drone:job": "job-1", "deeplink:claim": expect.any(Number) }],
        ["agentmux://warden", { view: "drone", "drone:section": "runs" }],
        ["agentmux://warden/jobs", { view: "drone", "drone:section": "runs" }],
        // The Factory pane's board, and its template picker (the widget bar's "New factory").
        ["agentmux://factory/board/work", { view: "factory", "factory:board": "work" }],
        ["agentmux://factory/new", { view: "factory", "factory:new": "1" }],
        ["agentmux://factory/setup", { view: "factory", "factory:setup": "1" }],
    ];
    it.each(rows)("%s", (link, meta) => {
        expect(plan(link).meta).toEqual(meta);
    });

    it("merges only the place into a pane that is already open", () => {
        expect(plan("agentmux://factory/new").focusMeta).toEqual({ "factory:new": "1" });
        expect(plan("agentmux://factory/setup").focusMeta).toEqual({ "factory:setup": "1" });
        expect(plan("agentmux://vault/cards").focusMeta).toEqual({ "vault:section": "cards" });
        expect(plan("agentmux://history").focusMeta).toEqual({ "audit:section": "conversations" });
        expect(plan("agentmux://drone/drones").focusMeta).toEqual({ "drone:section": "drones" });
        expect(plan("agentmux://drone/run/job-1").focusMeta).toEqual({
            "drone:section": "runs",
            "drone:job": "job-1",
            "deeplink:claim": expect.any(Number),
        });
    });

    it("says the setting to reveal", () => {
        expect(plan("agentmux://settings/recording#recording.engine").revealSetting).toBe("recording.engine");
    });

    it("opens the Vault on an entry by its opaque id", () => {
        const p = plan("agentmux://vault/entry/e_ab12cd34");
        expect(p.view).toBe("vault");
        expect(p.vaultEntry).toBe("e_ab12cd34");
        // The ask's time is the link's claim on the pane's focus, from the pane's first moment (SPEC_DEEP_LINK_FOCUS F1).
        expect(p.focusMeta).toMatchObject({ "vault:entry-link": "e_ab12cd34", "deeplink:claim": expect.any(Number) });
        expect(p.missing).toBeUndefined();
    });

    it("goes to the People pane in whichever tab holds it", () => {
        expect(plan("agentmux://people").switchTabs).toBe(true);
        expect(plan("agentmux://people/conversation/c1").switchTabs).toBe(true);
        expect(plan("agentmux://kanban").switchTabs).toBeUndefined();
    });

    it("is one pane: never more than one view in the plan (G10)", () => {
        for (const [link] of rows) expect(typeof plan(link).view).toBe("string");
    });
});
