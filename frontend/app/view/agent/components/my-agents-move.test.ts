// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { LanInstance } from "@/types/rpc/LanInstance";
import { describe, expect, it } from "vitest";
import { bringBackKind, broughtBackLine, computerChoices, movedLine } from "./my-agents-move";

const peer = (hostname: string, over: Partial<LanInstance> = {}): LanInstance =>
    ({ instance_id: `id-${hostname}-${over.channel ?? ""}-${over.install ?? ""}`, hostname, channel: "stable", os: "linux", install: "", ...over }) as LanInstance;

describe("computerChoices", () => {
    it("offers the other computers, never this one, by name", () => {
        const c = computerChoices([peer("Narko"), peer("charlie"), peer("Area54")], "narko");
        expect(c.map((x) => x.host)).toEqual(["Area54", "charlie"]);
        expect(c[1].os).toBe("linux");
    });

    it("offers nothing while this is the only computer", () => {
        expect(computerChoices([peer("narko")], "NARKO")).toEqual([]);
        expect(computerChoices([], "narko")).toEqual([]);
    });

    it("names the channel only when it is not the usual one, and asks for it only when two share a name", () => {
        const c = computerChoices([peer("gamerlove"), peer("charlie", { channel: "dev" })], "narko");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["charlie", "charlie (dev)"],
            ["gamerlove", "gamerlove"],
        ]);
        const both = computerChoices([peer("starpower"), peer("starpower", { channel: "dev" })], "narko");
        expect(both.map((x) => x.host).sort()).toEqual(["starpower/dev", "starpower/stable"]);
    });

    it("tells two installs of one channel apart by the install, in the name it asks for and the label", () => {
        const c = computerChoices([peer("starpower", { install: "windows-store" }), peer("starpower", { install: "standalone" })], "narko");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["starpower/stable/standalone", "starpower (standalone)"],
            ["starpower/stable/windows-store", "starpower (windows-store)"],
        ]);
    });

    it("lists a running AgentMux once", () => {
        const a = peer("charlie");
        expect(computerChoices([a, { ...a }], "narko")).toHaveLength(1);
    });
});

describe("what an answer says", () => {
    it("says where the agent is now, with the note the move gave", () => {
        expect(movedLine({ note: "start it there." }, "charlie")).toBe("Moved to charlie. start it there.");
        expect(movedLine({}, "charlie")).toBe("Moved to charlie.");
    });

    it("says an agent was brought back, or that there was nothing to bring back", () => {
        expect(broughtBackLine({ brought_back: true })).toContain("Brought back");
        expect(broughtBackLine({ brought_back: false, note: "it is not handed over: nothing to bring back" })).toBe("it is not handed over: nothing to bring back");
        expect(broughtBackLine({ brought_back: false })).toContain("nothing to bring back");
    });

    it("tells a moved agent from one that was only handed over", () => {
        expect(bringBackKind("moved")).toBe("moved");
        expect(bringBackKind("handed_over")).toBe("handed_over");
    });
});
