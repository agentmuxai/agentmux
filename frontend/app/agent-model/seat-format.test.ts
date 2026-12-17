// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** How a seat reads on the My Agents tile and in the pane header's tooltip. */

import { describe, expect, it } from "vitest";

import type { SeatSummary } from "@/types/rpc/SeatSummary";
import {
    leadName,
    readSeatMeta,
    roleLabel,
    seatBadgeText,
    seatReportsLine,
    seatHue,
    SEAT_ROLES,
    seatsByAgent,
    seatTooltipLine,
    specialtyBesideBadge,
    specialtyLabel,
    specialtyTitle,
} from "./seat-format";

const leader: SeatSummary = { role: "leader", qualifier: "product", lead: null, area: "agent pane, identity, …" };
const worker: SeatSummary = {
    role: "worker",
    qualifier: null,
    lead: { id: "uid-camper", name: "Camper" },
    area: "panes, layout, tabs",
};

describe("seat-format", () => {
    it("labels the role, with the qualifier after it", () => {
        expect(seatBadgeText(leader)).toBe("Leader · product");
        expect(seatBadgeText(worker)).toBe("Worker");
        expect(roleLabel("platform_tester")).toBe("Platform tester");
        expect(roleLabel("super")).toBe("Super agent");
        expect(roleLabel("captain")).toBe("captain");
    });

    it("names the lead: the operator, the agent, or one this machine can't name", () => {
        expect(leadName(null)).toBe("the operator");
        expect(leadName({ id: "x", name: "Camper" })).toBe("Camper");
        expect(leadName({ id: "x", name: null })).toBe("an agent on another machine");
    });

    it("names the specialty in a few words, and keeps the rest of the area for a hover", () => {
        expect(specialtyLabel(leader)).toBe("product");
        expect(specialtyBesideBadge(leader)).toBeNull();
        expect(specialtyTitle(leader)).toBe("agent pane, identity, …");
        expect(specialtyLabel(worker)).toBe("panes");
        expect(specialtyBesideBadge(worker)).toBe("panes");
        expect(specialtyTitle(worker)).toBe("panes, layout, tabs");
        const deploys = { qualifier: null, area: "Deploys and releases" };
        expect(specialtyLabel(deploys)).toBe("Deploys and releases");
        expect(specialtyTitle(deploys)).toBeUndefined();
        const longer = { qualifier: null, area: "Deploys and releases, the updater" };
        expect(specialtyBesideBadge(longer)).toBe("Deploys and releases");
        expect(specialtyTitle(longer)).toBe("Deploys and releases, the updater");
        expect(specialtyLabel({ qualifier: null, area: "one two three four five six" })).toBe("one two three four");
        expect(specialtyLabel({ qualifier: "website", area: "the public site" })).toBe("website");
        expect(specialtyBesideBadge({ qualifier: "website", area: "the public site" })).toBeNull();
        expect(specialtyLabel({ qualifier: "  ", area: "  " })).toBeNull();
        expect(specialtyLabel({ qualifier: null, area: null })).toBeNull();
        expect(specialtyTitle({ qualifier: "product", area: null })).toBeUndefined();
    });

    it("writes the tile's line and the tooltip's line", () => {
        expect(seatReportsLine(worker)).toBe("reports to Camper · panes, layout, tabs");
        expect(seatReportsLine({ lead: null, area: null })).toBe("reports to the operator");
        expect(seatTooltipLine(leader)).toBe("Leader · product — reports to the operator — agent pane, identity, …");
        expect(seatTooltipLine({ ...worker, area: null })).toBe("Worker — reports to Camper");
    });

    it("reads agent:seat from block meta, and nothing it can't trust", () => {
        expect(readSeatMeta({ "agent:seat": worker })).toEqual(worker);
        expect(readSeatMeta({ "agent:seat": { role: "leader" } })).toEqual({
            role: "leader",
            qualifier: null,
            lead: null,
            area: null,
        });
        expect(readSeatMeta({})).toBeNull();
        expect(readSeatMeta(undefined)).toBeNull();
        expect(readSeatMeta({ "agent:seat": { role: "boss" } })).toBeNull();
        expect(readSeatMeta({ "agent:seat": "leader" })).toBeNull();
        expect(readSeatMeta({ "agent:seat": { role: "worker", lead: { id: "" } } })?.lead).toBeNull();
    });

    it("lists each agent's seat by uid, its lead named from the same list", () => {
        const seats = seatsByAgent([
            { id: "uid-camper", name: "Camper", seat: { role: "leader", qualifier: "product", set_at_ms: 1 } },
            {
                id: "uid-w",
                name: "W",
                seat: { role: "worker", qualifier: "spawned", lead: "uid-camper", set_at_ms: 0 },
            },
            {
                id: "uid-far",
                name: "Far",
                seat: { role: "specialist", lead: "uid-elsewhere", area: " ", set_at_ms: 1 },
            },
            { id: "uid-none", name: "None" },
        ]);
        expect(seats.get("uid-camper")).toEqual({ role: "leader", qualifier: "product", lead: null, area: null });
        expect(seats.get("uid-w")?.lead).toEqual({ id: "uid-camper", name: "Camper" });
        expect(seats.get("uid-far")).toEqual({
            role: "specialist",
            qualifier: null,
            lead: { id: "uid-elsewhere", name: null },
            area: null,
        });
        expect(seats.has("uid-none")).toBe(false);
    });

    it("names a lead on another machine as it was set", () => {
        const seats = seatsByAgent([
            { id: "uid-w", name: "W", seat: { role: "worker", lead: "AgentY@narko", set_at_ms: 1 } },
            { id: "uid-x", name: "X", seat: { role: "worker", lead: "AgentX@narko", set_at_ms: 1 } },
        ]);
        expect(seats.get("uid-w")?.lead).toEqual({ id: "AgentY@narko", name: "AgentY@narko" });
        expect(seats.get("uid-x")?.lead?.name).toBe("AgentX@narko");
    });
});

describe("seatHue", () => {
    it("gives every role its own hue, named for the role", () => {
        const hues = SEAT_ROLES.map((r) => seatHue(r.value));
        expect(hues).toEqual(["seat-leader", "seat-worker", "seat-specialist", "seat-platform-tester", "seat-analyst", "seat-super"]);
        expect(new Set(hues).size).toBe(SEAT_ROLES.length);
    });

    it("gives a role this build does not know none, so its tag is neutral", () => {
        expect(seatHue("overseer")).toBeNull();
        expect(seatHue("")).toBeNull();
    });
});
