// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { LanInstance } from "@/types/rpc/LanInstance";
import { describe, expect, it } from "vitest";
import { bringBackKind, broughtBackLine, computerChoices, movedLine } from "./my-agents-move";

let nextAddress = 10;
/** A peer as srv lists it: every computer on one release has the same `instance_id`, its version; its address is its own. */
const peer = (hostname: string, over: Partial<LanInstance> = {}): LanInstance =>
    ({ instance_id: "v0.60.93", hostname, channel: "stable", os: "linux", install: "", install_id: "", address: `192.0.2.${nextAddress++}`, port: 29700, ...over }) as LanInstance;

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

    it("offers every computer on one version", () => {
        const c = computerChoices([peer("gamerlove", { install_id: "g" }), peer("charlie", { install_id: "c" }), peer("bookee", { install_id: "b" }), peer("narko", { install_id: "n" })], "narko");
        expect(c.map((x) => x.host)).toEqual(["bookee", "charlie", "gamerlove"]);
    });

    it("tells two installs of one version on one computer apart, by the channel", () => {
        const address = "192.0.2.195";
        const c = computerChoices([peer("starpower", { install_id: "live", address }), peer("starpower", { install_id: "test", address, port: 29703, channel: "dev-default-c93f" })], "cornelia");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["starpower/stable", "starpower"],
            ["starpower/dev-default-c93f", "starpower (dev-default-c93f)"],
        ]);
    });

    it("offers both channels of one install, which share its id", () => {
        const c = computerChoices([peer("starpower", { install_id: "one" }), peer("starpower", { install_id: "one", channel: "headless", port: 29701 })], "cornelia");
        expect(c.map((x) => x.host)).toEqual(["starpower/stable", "starpower/headless"]);
    });

    it("tells two that only the port tells apart by the port, and shows it", () => {
        const two = { address: "192.0.2.195", install: "standalone" };
        const c = computerChoices([peer("starpower", { ...two, install_id: "a" }), peer("starpower", { ...two, install_id: "b", port: 29702 })], "cornelia");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["starpower/stable/standalone:29700", "starpower (standalone, 192.0.2.195:29700)"],
            ["starpower/stable/standalone:29702", "starpower (standalone, 192.0.2.195:29702)"],
        ]);
    });

    it("tells two computers of one name and one port apart by the install's id", () => {
        const c = computerChoices([peer("mac", { install_id: "aaa", address: "192.0.2.4" }), peer("mac", { install_id: "bbb", address: "192.0.2.5" })], "narko");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["aaa", "mac (192.0.2.4:29700)"],
            ["bbb", "mac (192.0.2.5:29700)"],
        ]);
    });

    it("lists a running AgentMux once, found twice or at a second address", () => {
        const a = peer("charlie", { install_id: "c" });
        expect(computerChoices([a, { ...a }], "narko")).toHaveLength(1);
        expect(computerChoices([a, { ...a, address: "2001:db8::1" }], "narko").map((x) => x.host)).toEqual(["charlie"]);
        const old = peer("bookee");
        expect(computerChoices([old, { ...old }], "narko")).toHaveLength(1);
    });

    it("offers every peer from before install_id was advertised, also one that names no channel", () => {
        const none = { install_id: undefined };
        const c = computerChoices([peer("charlie", none), peer("bookee", none), peer("starpower", none), peer("starpower", { ...none, channel: "", port: 29701 })], "narko");
        expect(c.map((x) => x.host)).toEqual(["bookee", "charlie", "starpower/stable", "starpower:29701"]);
        expect(new Set(c.map((x) => x.label)).size).toBe(4);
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
