// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Every trigger kind names an icon for its tile; each name must be one the vendored Font Awesome
// stylesheets define, or the tile would show a blank where the icon belongs.

import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { EVENT_SOURCES, triggerKindIcon } from "./drone-trigger-kind";

const CSS_DIR = join(process.cwd(), "public", "fontawesome", "css");
const css = readdirSync(CSS_DIR)
    .filter((f) => f.endsWith(".css"))
    .map((f) => readFileSync(join(CSS_DIR, f), "utf8"))
    .join("\n");
const exists = (name: string) => new RegExp(`\\.fa-${name}\\b`).test(css);

describe("trigger icons", () => {
    it("gives every trigger kind and event source an icon the vendored stylesheets define", () => {
        for (const kind of ["cron", "every", "once", "manual", "future_kind"]) {
            expect(exists(triggerKindIcon(kind)), `${kind}: ${triggerKindIcon(kind)}`).toBe(true);
        }
        for (const source of EVENT_SOURCES) {
            expect(exists(triggerKindIcon("event", source)), `event/${source}: ${triggerKindIcon("event", source)}`).toBe(true);
        }
    });
});
