// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The feature-highlights data (features.mjs): each feature uses scripted agents that exist, panes that can be opened, a theme the
// app has, and a drone whose graph is a real one (known kinds, edges between its own nodes); nothing in it names a real host,
// account or person.

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { agentsOf } from "../landing-scenes/agents.mjs";
import { PANE_OPEN_VIEWS } from "../landing-scenes/scenes.mjs";
import { DEFAULT_THEME_LABEL, FEATURES, FEATURE_WIDGETS, MORNING_DRONE, featurePaneCount } from "./features.mjs";

const read = (rel) => readFileSync(new URL(`../../../${rel}`, import.meta.url), "utf8");
const THEMES = [...read("frontend/app/themes/omarchy/omarchy-themes.ts").matchAll(/id: "([^"]+)", label: "([^"]+)"/g)].map((m) => ({ id: m[1], label: m[2] }));
const KINDS = JSON.parse(read("frontend/app/view/drone/drone-kinds.generated.json")).kinds.map((k) => k.kind);

describe("the feature highlights", () => {
    it("have distinct ids and shot ids", () => {
        expect(new Set(FEATURES.map((f) => f.id)).size).toBe(FEATURES.length);
        expect(new Set(FEATURES.map((f) => f.shot)).size).toBe(FEATURES.length);
        for (const f of FEATURES) expect(f.shot).toBe(`feature-${f.id}`);
    });

    it("start only scripted agents of their scene, once each", () => {
        for (const f of FEATURES) {
            const known = agentsOf(f.scene).map((a) => a.name);
            expect(new Set(f.agents).size, f.id).toBe(f.agents.length);
            for (const name of f.agents) expect(known, `${f.id}: ${name}`).toContain(name);
        }
    });

    it("open panes that can be opened, split against a pane that is already there", () => {
        for (const f of FEATURES) {
            const there = new Set(f.agents);
            for (const p of f.open) {
                if (p.widget) expect(Object.keys(FEATURE_WIDGETS), `${f.id}: ${p.widget}`).toContain(p.widget);
                else {
                    expect(PANE_OPEN_VIEWS.has(p.view), `${f.id}: ${p.view}`).toBe(true);
                    expect(there.has(p.split.of), `${f.id}: ${p.key} splits against ${p.split.of}`).toBe(true);
                }
                there.add(p.key);
            }
            expect(featurePaneCount(f)).toBe(f.agents.length + f.open.length);
        }
    });

    it("name widgets as the app lists them", () => {
        const atlas = read("frontend/app/view/atlas/atlas.tsx");
        const drone = read("frontend/app/view/drone/drone.tsx");
        expect(atlas).toContain(`label: "${FEATURE_WIDGETS.atlas.label}"`);
        expect(atlas).toContain(`icon: "${FEATURE_WIDGETS.atlas.icon}"`);
        expect(drone).toContain(`label: "${FEATURE_WIDGETS.drone.label}"`);
        expect(drone).toContain(`icon: "${FEATURE_WIDGETS.drone.icon}"`);
    });

    it("use themes the app has, and the default one is the first of its list", () => {
        expect(THEMES[0].label).toBe(DEFAULT_THEME_LABEL);
        for (const f of FEATURES.filter((x) => x.theme)) {
            const theme = THEMES.find((t) => t.label === f.theme);
            expect(theme, f.id).toBeTruthy();
            expect(theme.id, f.id).toBe(`omarchy-${f.theme.toLowerCase().replace(/\s+/g, "-")}`);
        }
    });

    it("save a drone whose graph is made of known kinds and whose edges join its own nodes", () => {
        const ids = new Set(MORNING_DRONE.graph.nodes.map((n) => n.id));
        expect(ids.size).toBe(MORNING_DRONE.graph.nodes.length);
        for (const n of MORNING_DRONE.graph.nodes) expect(KINDS, n.id).toContain(n.data.kind);
        for (const e of MORNING_DRONE.graph.edges) {
            expect(ids.has(e.source), e.id).toBe(true);
            expect(ids.has(e.target), e.id).toBe(true);
        }
        expect(FEATURES.find((f) => f.drone)?.drone).toBe(MORNING_DRONE);
    });

    it("name no real host, account, person or path", () => {
        const text = JSON.stringify(FEATURES);
        expect(text).not.toMatch(/C:\\\\|\/Users\/|@[a-z0-9-]+\.(com|ai|io)\b|narko|area54|charlie|gamerlove|starpower/i);
    });
});
