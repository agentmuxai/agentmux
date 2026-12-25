// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The "no visible Swarm" check: what counts as text, what the allow-list lets through, and the tree itself. */

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { demoLabels, lines, offenders, strings } from "./check-no-swarm-strings.mjs";

const allowlist = JSON.parse(readFileSync("scripts/swarm-allowlist.json", "utf8"));

describe("the no-Swarm check", () => {
    it("reads values, not keys", () => {
        const found = strings({ swarm: { open: "Open Fleet" }, a: ["x"], n: 1 });
        expect(found).toEqual([["swarm.open", "Open Fleet"], ["a.0", "x"]]);
        expect(offenders(found, allowlist)).toEqual([]);
    });

    it("fails on the word in any case", () => {
        const found = strings({ a: "Open Swarm", b: "in the swarm", c: "Fleet" });
        expect(offenders(found, allowlist)).toEqual(["a", "b"]);
    });

    it("lets a cited spec and a stored key through, but not the word beside them", () => {
        const found = strings({
            a: "See docs/specs/SPEC_SWARM_SECTIONS_2026_10_24.md and swarm:retiredrows.",
            b: "The Swarm (docs/specs/SPEC_SWARM_SECTIONS_2026_10_24.md)",
        });
        expect(offenders(found, allowlist)).toEqual(["b"]);
    });

    it("reads the web demo's labels, not its view names", () => {
        const source = '{ phase: "swarm", label: "Swarm" }, entry("swarm", "Old Swarm", "people-group")';
        expect(demoLabels(source)).toEqual([["Swarm", "Swarm"], ["Old Swarm", "Old Swarm"]]);
    });

    it("reads every line of the README, and lets the view id in its table through", () => {
        const found = lines("| **Fleet** | people-group | `swarm` | Every agent |\nOpen the Swarm pane");
        expect(offenders(found, allowlist)).toEqual(["line 2"]);
    });

    it("gives every allow-list entry a reason", () => {
        for (const entry of allowlist) expect(entry.reason).toBeTruthy();
    });

    it("passes on this tree", () => {
        expect(execFileSync("node", ["scripts/check-no-swarm-strings.mjs"], { encoding: "utf8" })).toContain("says Swarm");
    });
});
