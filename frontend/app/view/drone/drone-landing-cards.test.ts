// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { mkTemplate } from "@/app/view/warden-jobs/jobs-fixtures";
import type { DroneCardInfo } from "@/types/rpc/DroneCardInfo";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { JobTemplateInfo } from "@/types/rpc/JobTemplateInfo";

import { droneStatus, isDevelopmentTemplate, madeBy, runWord, shownDrones, startsOn, startsOnIcon, templateMatches, touches } from "./drone-landing-cards";

const drone = (id: string, name: string, updated_at: number, description = ""): DroneDefinition => ({
    id,
    name,
    description,
    graph: { nodes: [], edges: [] },
    viewport: { x: 0, y: 0, zoom: 1 },
    created_at: 1,
    updated_at,
});

function tpl(id: string, trigger: Record<string, unknown> | null, outputs: string[]): JobTemplateInfo {
    const base = mkTemplate();
    return { ...base, id, manifest: { ...base.manifest!, id, name: id, kind: "drone", trigger, outputs } };
}

describe("what starts a template", () => {
    it("is said for each kind of trigger and each event source", () => {
        expect(startsOn(tpl("a", { kind: "cron" }, []))).toBe("On a schedule");
        expect(startsOn(tpl("a", { kind: "manual" }, []))).toBe("From a button");
        expect(startsOn(tpl("a", null, []))).toBe("From a button");
        expect(startsOn(tpl("a", { kind: "event", source: "webhook_local" }, []))).toBe("When a request arrives");
        expect(startsOn(tpl("a", { kind: "event", source: "file_watch" }, []))).toBe("When a file changes");
        expect(startsOn(tpl("a", { kind: "event", source: "poll" }, []))).toBe("When a web address changes");
        expect(startsOn(tpl("a", { kind: "event", source: "other" }, []))).toBe("When something happens");
    });

    it("carries the trigger's glyph for each kind of trigger and each event source", () => {
        expect(startsOnIcon(tpl("a", { kind: "cron" }, []))).toBe("calendar-check");
        expect(startsOnIcon(tpl("a", { kind: "manual" }, []))).toBe("hand");
        expect(startsOnIcon(tpl("a", null, []))).toBe("hand");
        expect(startsOnIcon(tpl("a", { kind: "event", source: "webhook_local" }, []))).toBe("link");
        expect(startsOnIcon(tpl("a", { kind: "event", source: "file_watch" }, []))).toBe("eye");
        expect(startsOnIcon(tpl("a", { kind: "event", source: "poll" }, []))).toBe("arrows-rotate");
        expect(startsOnIcon(tpl("a", { kind: "event", source: "other" }, []))).toBe("circle-dot");
    });
});

describe("what a template touches", () => {
    it("names messages, tasks and anything outside, at most three", () => {
        expect(touches(tpl("a", null, ["message:owner"]))).toEqual(["Tells an agent"]);
        expect(touches(tpl("a", null, ["message:others", "kanban_task"]))).toEqual(["Tells an agent", "Files a task"]);
        expect(touches(tpl("a", null, ["message:owner", "kanban_task", "ci_rerun", "pull_request"]))).toHaveLength(3);
        expect(touches(tpl("a", null, ["ci_rerun"]))).toEqual(["Changes something outside"]);
        expect(touches(tpl("a", null, []))).toEqual([]);
    });

    it("keeps the templates about developing AgentMux apart", () => {
        expect(isDevelopmentTemplate(tpl("agentmux.verify-release", null, []))).toBe(true);
        expect(isDevelopmentTemplate(tpl("agentmux.daily-briefing", null, []))).toBe(false);
    });
});

describe("a drone's card", () => {
    const card = (over: Partial<DroneCardInfo>): DroneCardInfo => ({ id: "d", owner: "", enabled_jobs: 0, last_run: null, ...over });

    it("says who made it only when an agent did", () => {
        expect(madeBy(card({ owner: "loap" }))).toBe("loap");
        expect(madeBy(card({ owner: "operator" }))).toBeNull();
        expect(madeBy(card({ owner: "" }))).toBeNull();
        expect(madeBy(undefined)).toBeNull();
    });

    it("says running, needs you, on or off, in that order of importance", () => {
        expect(droneStatus(card({ enabled_jobs: 1, last_run: { status: "running", ended_at: 0 } })).label).toBe("Running");
        expect(droneStatus(card({ enabled_jobs: 1, last_run: { status: "needs_attention", ended_at: 0 } })).tone).toBe("warn");
        expect(droneStatus(card({ enabled_jobs: 1 })).label).toBe("On");
        expect(droneStatus(card({})).label).toBe("Off");
        expect(droneStatus(undefined).label).toBe("Off");
    });
});

describe("the drones shown", () => {
    const drones = [drone("a", "Beta", 10), drone("b", "Alpha", 5), drone("c", "Gamma", 1, "tells the news")];
    const cards: Record<string, DroneCardInfo> = { c: { id: "c", owner: "", enabled_jobs: 0, last_run: { status: "done", ended_at: 100 } } };

    it("come newest use first, a run counting as use, or by name", () => {
        expect(shownDrones(drones, cards, "", "recent").map((d) => d.id)).toEqual(["c", "a", "b"]);
        expect(shownDrones(drones, cards, "", "name").map((d) => d.id)).toEqual(["b", "a", "c"]);
    });

    it("are narrowed by the filter, on the name and the description", () => {
        expect(shownDrones(drones, cards, "news", "name").map((d) => d.id)).toEqual(["c"]);
        expect(shownDrones(drones, cards, "zzz", "name")).toEqual([]);
    });

    it("leave the list they were given as it was", () => {
        shownDrones(drones, cards, "", "name");
        expect(drones.map((d) => d.id)).toEqual(["a", "b", "c"]);
    });
});

describe("a template and the filter", () => {
    it("matches on its name, its description or its id", () => {
        const t = tpl("agentmux.daily-briefing", null, []);
        t.manifest!.name = "Daily briefing";
        expect(templateMatches(t, "brief")).toBe(true);
        expect(templateMatches(t, "daily-briefing")).toBe(true);
        expect(templateMatches(t, "nothing like it")).toBe(false);
        expect(templateMatches(t, "")).toBe(true);
    });
});

describe("how a run ended", () => {
    it("is a plain word, not the engine's status name", () => {
        expect(runWord("done")).toBe("ok");
        expect(runWord("needs_attention")).toBe("needs you");
        expect(runWord("failed")).toBe("failed");
        expect(runWord("something_new")).toBe("something_new");
    });
});
