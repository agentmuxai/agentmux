// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { platformLabel, remoteChip, remoteLine, remoteSections, seenAgo, type RemoteHost, type SwarmOtherInstances } from "./swarm-remote";

const agent = (name: string) => ({ name, block_id: `blk-${name}` });
const channel = (name: string, agents: string[], stale = false) => ({
    channel: name,
    seen_at_ms: 1000,
    stale,
    agents: agents.map(agent),
});
const data = (hosts: RemoteHost[]): SwarmOtherInstances => ({ hostname: "niche", channel: "stable", hosts });

describe("remoteSections", () => {
    it("names this machine's other channels, since it always has its own too", () => {
        const s = remoteSections(
            data([{ host_id: "host:niche", display_name: "niche", tier: "host", channels: [channel("dev-fix-lan", ["Loap"])] }])
        );
        expect(s.map((x) => [x.title, x.badge])).toEqual([["niche · dev-fix-lan", "this machine"]]);
    });

    it("names a LAN host alone when it has one channel, and with the channel when it has two", () => {
        const s = remoteSections(
            data([
                { host_id: "lan:atrium", display_name: "Atrium", tier: "lan", channels: [channel("stable", ["Manoz"])] },
                {
                    host_id: "lan:stockroom",
                    display_name: "stockroom",
                    tier: "lan",
                    channels: [channel("stable", ["Opaz"]), channel("dev", ["Korp"])],
                },
            ])
        );
        expect(s.map((x) => x.title)).toEqual(["Atrium", "stockroom · dev", "stockroom · stable"]);
    });

    it("orders this machine, then LAN, then cloud, and sorts agents by name", () => {
        const s = remoteSections(
            data([
                { host_id: "cloud:x", display_name: "home", tier: "cloud", channels: [channel("stable", ["b", "A"])] },
                { host_id: "lan:a", display_name: "Atrium", tier: "lan", channels: [channel("stable", ["Manoz"])] },
                { host_id: "host:niche", display_name: "niche", tier: "host", channels: [channel("dev", ["Loap"])] },
            ])
        );
        expect(s.map((x) => x.badge)).toEqual(["this machine", "LAN", "cloud"]);
        expect(s[2].agents.map((a) => a.name)).toEqual(["A", "b"]);
    });

    it("leaves out a channel with no agents, and has nothing for no data", () => {
        expect(
            remoteSections(data([{ host_id: "host:niche", display_name: "niche", tier: "host", channels: [channel("dev", [])] }]))
        ).toEqual([]);
        expect(remoteSections(null)).toEqual([]);
        expect(remoteSections(data([]))).toEqual([]);
    });

    it("keeps keys stable and carries staleness", () => {
        const s = remoteSections(
            data([{ host_id: "host:niche", display_name: "niche", tier: "host", channels: [channel("dev", ["Loap"], true)] }])
        );
        expect(s[0].key).toBe("host:niche/dev");
        expect(s[0].stale).toBe(true);
    });
});

describe("seenAgo", () => {
    it("reads seconds, minutes and hours", () => {
        expect(seenAgo(0, 45_000)).toBe("seen 45s ago");
        expect(seenAgo(0, 5 * 60_000)).toBe("seen 5m ago");
        expect(seenAgo(0, 3 * 3600_000)).toBe("seen 3h ago");
    });
});

// SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md section 3.
describe("platformLabel", () => {
    it("names the three platforms an instance advertises", () => {
        expect(platformLabel("windows")).toBe("Windows");
        expect(platformLabel("macos")).toBe("macOS");
        expect(platformLabel("linux")).toBe("Linux");
    });

    it("gives no tag for anything else: unknown, missing, or text a peer made up", () => {
        for (const v of [undefined, null, "", "freebsd", "Windows", "<b>linux</b>", "constructor", "__proto__", "toString"]) {
            expect(platformLabel(v as string | null | undefined)).toBeNull();
        }
    });
});

describe("remoteSections: platform", () => {
    const withOs = (os: string | undefined) => ({ ...channel("stable", ["Manoz"]), os });

    it("carries each section's own platform, so two instances on one host keep theirs", () => {
        const s = remoteSections(
            data([
                {
                    host_id: "lan:niche",
                    display_name: "niche",
                    tier: "lan",
                    channels: [{ ...withOs("windows"), channel: "stable" }, { ...withOs("linux"), channel: "wsl" }],
                },
                { host_id: "lan:a", display_name: "Atrium", tier: "lan", channels: [withOs("macos")] },
            ])
        );
        expect(s.map((x) => [x.title, x.platform])).toEqual([
            ["Atrium", "macOS"],
            ["niche · stable", "Windows"],
            ["niche · wsl", "Linux"],
        ]);
    });

    it("has no platform for a peer that did not advertise one", () => {
        const s = remoteSections(data([{ host_id: "lan:old", display_name: "old", tier: "lan", channels: [withOs(undefined)] }]));
        expect(s[0].platform).toBeNull();
    });

    it("carries how the section was found", () => {
        const s = remoteSections(data([{ host_id: "cloud:x", display_name: "home", tier: "cloud", channels: [withOs("linux")] }]));
        expect([s[0].tier, s[0].badge]).toEqual(["cloud", "cloud"]);
    });
});

describe("remoteChip", () => {
    it("maps each reported state onto the local chip's terms", () => {
        const of = (s: string) => {
            const c = remoteChip(s, false);
            return c && [c.status, c.awaitingUser, c.label];
        };
        expect(of("working")).toEqual(["working", false, "Working"]);
        expect(of("waiting")).toEqual(["working", true, "Waiting for an answer"]);
        expect(of("idle")).toEqual(["idle", false, "Idle"]);
        expect(of("stopped")).toEqual(["stopped", false, "Stopped"]);
        expect(of("error")).toEqual(["crashed", false, "Exited with an error"]);
    });

    it("shows nothing for no state, an unknown state, or a stale section", () => {
        expect(remoteChip(undefined, false)).toBeNull();
        expect(remoteChip("", false)).toBeNull();
        // Self-reported by another instance: never trusted to be one we know.
        expect(remoteChip("dreaming", false)).toBeNull();
        expect(remoteChip("toString", false)).toBeNull();
        expect(remoteChip("working", true)).toBeNull();
    });
});

describe("remoteLine", () => {
    it("shows a shared line, and nothing for none, a blank one, a non-string or a stale section", () => {
        expect(remoteLine("Fixing the login race", false)).toBe("Fixing the login race");
        expect(remoteLine("  Building  ", false)).toBe("Building");
        expect(remoteLine(undefined, false)).toBeNull();
        expect(remoteLine("   ", false)).toBeNull();
        // Self-reported by another instance: anything but a string is ignored.
        expect(remoteLine(7 as unknown as string, false)).toBeNull();
        expect(remoteLine("Fixing the login race", true)).toBeNull();
    });
});
