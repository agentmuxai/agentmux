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
        const c = computerChoices([peer("Maple"), peer("cedar"), peer("Alder7")], "maple");
        expect(c.map((x) => x.host)).toEqual(["Alder7", "cedar"]);
        expect(c[1].os).toBe("linux");
    });

    it("offers nothing while this is the only computer", () => {
        expect(computerChoices([peer("maple")], "MAPLE")).toEqual([]);
        expect(computerChoices([], "maple")).toEqual([]);
    });

    it("names the channel only when it is not the usual one, and asks for it only when two share a name", () => {
        const c = computerChoices([peer("elm"), peer("cedar", { channel: "dev" })], "maple");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["cedar", "cedar (dev)"],
            ["elm", "elm"],
        ]);
        const both = computerChoices([peer("willow"), peer("willow", { channel: "dev" })], "maple");
        expect(both.map((x) => x.host).sort()).toEqual(["willow/dev", "willow/stable"]);
    });

    it("tells two installs of one channel apart by the install, in the name it asks for and the label", () => {
        const c = computerChoices([peer("willow", { install: "windows-store" }), peer("willow", { install: "standalone" })], "maple");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["willow/stable/standalone", "willow (standalone)"],
            ["willow/stable/windows-store", "willow (windows-store)"],
        ]);
    });

    it("offers every computer on one version", () => {
        const c = computerChoices([peer("elm", { install_id: "g" }), peer("cedar", { install_id: "c" }), peer("beech", { install_id: "b" }), peer("maple", { install_id: "n" })], "maple");
        expect(c.map((x) => x.host)).toEqual(["beech", "cedar", "elm"]);
    });

    it("tells two installs of one version on one computer apart, by the channel", () => {
        const address = "192.0.2.195";
        const c = computerChoices([peer("willow", { install_id: "live", address }), peer("willow", { install_id: "test", address, port: 29703, channel: "dev-default-a1b2" })], "dogwood");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["willow/stable", "willow"],
            ["willow/dev-default-a1b2", "willow (dev-default-a1b2)"],
        ]);
    });

    it("offers both channels of one install, which share its id", () => {
        const c = computerChoices([peer("willow", { install_id: "one" }), peer("willow", { install_id: "one", channel: "headless", port: 29701 })], "dogwood");
        expect(c.map((x) => x.host)).toEqual(["willow/stable", "willow/headless"]);
    });

    it("tells two that only the port tells apart by the port, and shows it", () => {
        const two = { address: "192.0.2.195", install: "standalone" };
        const c = computerChoices([peer("willow", { ...two, install_id: "a" }), peer("willow", { ...two, install_id: "b", port: 29702 })], "dogwood");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["willow/stable/standalone:29700", "willow (standalone, 192.0.2.195:29700)"],
            ["willow/stable/standalone:29702", "willow (standalone, 192.0.2.195:29702)"],
        ]);
    });

    it("tells two computers of one name and one port apart by the install's id", () => {
        const c = computerChoices([peer("mac", { install_id: "aaa", address: "192.0.2.4" }), peer("mac", { install_id: "bbb", address: "192.0.2.5" })], "maple");
        expect(c.map((x) => [x.host, x.label])).toEqual([
            ["aaa", "mac (192.0.2.4:29700)"],
            ["bbb", "mac (192.0.2.5:29700)"],
        ]);
    });

    it("lists a running AgentMux once, found twice or at a second address", () => {
        const a = peer("cedar", { install_id: "c" });
        expect(computerChoices([a, { ...a }], "maple")).toHaveLength(1);
        expect(computerChoices([a, { ...a, address: "2001:db8::1" }], "maple").map((x) => x.host)).toEqual(["cedar"]);
        const old = peer("beech");
        expect(computerChoices([old, { ...old }], "maple")).toHaveLength(1);
    });

    it("offers every peer from before install_id was advertised, also one that names no channel", () => {
        const none = { install_id: undefined };
        const c = computerChoices([peer("cedar", none), peer("beech", none), peer("willow", none), peer("willow", { ...none, channel: "", port: 29701 })], "maple");
        expect(c.map((x) => x.host)).toEqual(["beech", "cedar", "willow/stable", "willow:29701"]);
        expect(new Set(c.map((x) => x.label)).size).toBe(4);
    });
});

describe("what an answer says", () => {
    it("says where the agent is now, with the note the move gave", () => {
        expect(movedLine({ note: "start it there." }, "cedar")).toBe("Moved to cedar. start it there.");
        expect(movedLine({}, "cedar")).toBe("Moved to cedar.");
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

describe("movedLine with warnings", () => {
    it("says what did not arrive as it was", () => {
        const cut = "memory file notes.md could not be read and was left out";
        expect(movedLine({ status: "moved", warnings: [cut] }, "charlie")).toContain(cut);
        expect(movedLine({ status: "moved", warnings: [] }, "charlie")).toBe("Moved to charlie.");
    });
});
