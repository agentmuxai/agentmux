// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { LOCAL_PART_ID, localPartLabel, partsByOrigin } from "./swarm-origin-parts";

const section = (key: string, title: string) => ({ key, title, badge: "LAN", platform: null as string | null });
const SECTIONS = [section("h/other", "niche · dev"), section("lan/a", "Atrium"), section("lan/b", "chamber")];
const remote = new Map([
    ["r1", { section: SECTIONS[1] }],
    ["r2", { section: SECTIONS[2] }],
    ["r3", { section: SECTIONS[1] }],
]);

describe("partsByOrigin", () => {
    it("gives a computer's part the tags its heading shows: how it was found, then its system", () => {
        const sections = [{ ...section("lan/a", "Atrium"), platform: "macOS" }, section("lan/b", "chamber")];
        const rows = new Map([["r1", { section: sections[0] }], ["r2", { section: sections[1] }]]);
        const parts = partsByOrigin(["r1", "r2"], rows, sections, "niche", true);
        expect(parts.map((p) => p.tags)).toEqual([[], ["LAN", "macOS"], ["LAN"]]);
    });

    it("puts this machine first, then each other place in the sections' order, keeping the list's order inside each", () => {
        const parts = partsByOrigin(["r2", "w1", "r1", "w2", "r3"], remote, SECTIONS, "niche", false);
        expect(parts.map((p) => [p.label, p.keys])).toEqual([
            ["niche", ["w1", "w2"]],
            ["Atrium", ["r1", "r3"]],
            ["chamber", ["r2"]],
        ]);
        expect(parts[0].id).toBe(LOCAL_PART_ID);
        expect(parts.map((p) => p.local)).toEqual([true, false, false]);
    });

    it("leaves out a place with no row left, which is how a filter hides its label", () => {
        expect(partsByOrigin(["r2"], remote, SECTIONS, "niche", false).map((p) => p.label)).toEqual(["chamber"]);
    });

    it("keeps this machine's part while it has stopped agents to list, rows or not", () => {
        expect(partsByOrigin([], remote, SECTIONS, "niche", true).map((p) => p.label)).toEqual(["niche"]);
        expect(partsByOrigin([], remote, SECTIONS, "niche", false)).toEqual([]);
    });

    it("drops a remote row whose section is gone", () => {
        const gone = new Map([["x", { section: section("gone/z", "Gone") }]]);
        expect(partsByOrigin(["x", "w1"], gone, SECTIONS, "niche", false).map((p) => p.keys)).toEqual([["w1"]]);
    });
});

describe("localPartLabel", () => {
    it("names the channel only when others run on this machine", () => {
        expect(localPartLabel("niche", "stable", false)).toBe("niche");
        expect(localPartLabel("niche", "stable", true)).toBe("niche · stable");
        expect(localPartLabel(undefined, undefined, false)).toBe("This machine");
    });
});
