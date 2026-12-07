// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The tutorials' data (tutorials.mjs): each is set in a scene that exists, its cards are aimed at that scene's agents, its frames
// run in the order of the steps (each adds to the one before and none takes anything away), and the shots come out one per frame
// with distinct ids.

import { describe, expect, it } from "vitest";
import { agentsOf, scenesScript } from "../landing-scenes/agents.mjs";
import { SCENES } from "../landing-scenes/scenes.mjs";
import { PROJECT_FILES } from "../landing-scenes/site.mjs";
import { shots } from "./shots.mjs";
import { TUTORIALS, frameShotId } from "./tutorials.mjs";

describe("the tutorials", () => {
    it("each is set in a scene that exists and keeps only panes a scene can have", () => {
        for (const t of TUTORIALS) {
            const scene = SCENES.find((s) => s.id === t.scene);
            expect(scene, `${t.id}: scene ${t.scene}`).toBeTruthy();
            expect(t.keep.every((k) => ["sysinfo", "swarm"].includes(k))).toBe(true);
        }
    });

    it("every card is aimed at one of the scene's agents, and each agent has a card", () => {
        for (const t of TUTORIALS) {
            const names = agentsOf(t.scene).map((a) => a.name);
            expect(t.cards.every((c) => names.includes(c.agent)), t.id).toBe(true);
            expect(new Set(t.cards.map((c) => c.agent))).toEqual(new Set(names));
        }
    });

    it("the frames add to each other: cards, then prompts, then more waiting, never less", () => {
        for (const t of TUTORIALS) {
            expect(t.frames.length).toBeGreaterThanOrEqual(2);
            for (const [i, f] of t.frames.entries()) {
                if (i === 0) continue;
                const prev = t.frames[i - 1];
                expect(!prev.cards || f.cards, `${t.id}/${f.id} keeps the cards`).toBe(true);
                expect(!prev.prompts || f.prompts, `${t.id}/${f.id} keeps the prompts`).toBe(true);
                expect(f.waitMs).toBeGreaterThanOrEqual(prev.waitMs);
            }
            // A step's frame cannot show agents working when nobody has prompted them.
            expect(t.frames.every((f) => f.prompts || !f.waitMs)).toBe(true);
        }
    });

    it("one shot per frame, with distinct ids named after the tutorial and the frame", () => {
        const ids = TUTORIALS.flatMap((t) => t.frames.map((f) => frameShotId(t, f)));
        expect(new Set(ids).size).toBe(ids.length);
        expect(shots.map((s) => s.id)).toEqual(ids);
        expect(ids.every((id) => /^tutorial-[a-z0-9-]+$/.test(id))).toBe(true);
    });

    it("a file a frame writes starts from what the project writes and ends as the scripted agent's Edit shows it", () => {
        const script = JSON.stringify(scenesScript("D:/demo"));
        for (const t of TUTORIALS) {
            for (const f of t.frames.flatMap((fr) => fr.files ?? [])) {
                expect(PROJECT_FILES[f.file], `${f.file} is a project file`).toContain(f.from);
                expect(script, `${f.file}: the scripted Edit writes these rows`).toContain(JSON.stringify(f.to).slice(1, -1));
            }
        }
    });

    it("nothing in a tutorial can name a real host, account or person", () => {
        const text = JSON.stringify(TUTORIALS);
        expect(text).not.toMatch(/@(?!.*\.example)[a-z0-9-]+\.[a-z]{2,}/i);
        expect(text).not.toMatch(/\b\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}\b/);
        expect(text).not.toMatch(/[A-Za-z]:[\/]/);
    });
});
