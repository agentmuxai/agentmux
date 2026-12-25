// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The links AgentMux's own instructions tell an agent to write still open. */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { classifyHref } from "@/app/element/link-target";
import { parseLink } from "./parse";
import { openableViews } from "./registry";

const SEED = join(__dirname, "../../../crates/srv-core/operator-config-seed.json");
const entries = (JSON.parse(readFileSync(SEED, "utf8")) as { entries: Array<{ id: string; instructions: string }> }).entries;
const text = entries.find((e) => e.id === "operator-config-rich-output")?.instructions ?? "";
const section = text.slice(text.indexOf("**Links to places in AgentMux.**"));

describe("the links the Operator Config names", () => {
    it("are each a place, a task or an agent the app opens", () => {
        const links = section.match(/agentmux:\/\/[a-z0-9/-]+/g) ?? [];
        expect(links.length).toBeGreaterThanOrEqual(4);
        expect(links.map((l) => [l, classifyHref(l).kind])).toEqual(links.map((l) => [l, expect.stringMatching(/^(place|task|agent)$/)]));
    });

    it("name only views that open alone", () => {
        const list = section.slice(section.indexOf("with the view one of"), section.indexOf("Use the place's own name"));
        const views = [...list.matchAll(/`([a-z-]+)`/g)].map((m) => m[1]);
        expect(views.length).toBeGreaterThan(10);
        const open = openableViews().map((v) => v.id);
        for (const view of views) {
            // Parsed, not looked up: a view may be named by an alias (`fleet`).
            const read = parseLink(`agentmux://${view}`);
            expect(read.ok, view).toBe(true);
            if (read.ok === true) expect(open, view).toContain(read.link.view);
        }
    });
});
