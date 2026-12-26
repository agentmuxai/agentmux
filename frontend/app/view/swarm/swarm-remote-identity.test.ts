// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { remoteRows, remoteSections, sameAnswer, type RemoteAgent, type RemoteChannel, type SwarmOtherInstances } from "./swarm-remote";
import { stableRemoteRows } from "./swarm-remote-identity";

const agent = (name: string, over: Partial<RemoteAgent> = {}): RemoteAgent => ({ name, block_id: "", status: "idle", line: "reading", ...over });
const answer = (agents: RemoteAgent[], over: Partial<RemoteChannel> = {}): SwarmOtherInstances => ({
    hostname: "desk",
    channel: "stable",
    cloud: "ok",
    hosts: [{ host_id: "lan:shed", display_name: "Shed", tier: "lan", channels: [{ channel: "stable", seen_at_ms: 1000, stale: false, agents, ...over }] }],
});
const rows = (data: SwarmOtherInstances) => remoteRows(remoteSections(data));

describe("sameAnswer", () => {
    it("is true when only the last-seen times moved", () => {
        expect(sameAnswer(answer([agent("A")]), answer([agent("A")], { seen_at_ms: 9000 }))).toBe(true);
        expect(sameAnswer(null, null)).toBe(true);
    });

    it("sees a changed line, a changed state, an agent that left, and a changed cloud read", () => {
        const before = answer([agent("A"), agent("B")]);
        expect(sameAnswer(before, answer([agent("A"), agent("B", { line: "writing" })]))).toBe(false);
        expect(sameAnswer(before, answer([agent("A"), agent("B", { status: "working" })]))).toBe(false);
        expect(sameAnswer(before, answer([agent("A")]))).toBe(false);
        expect(sameAnswer(before, { ...answer([agent("A"), agent("B")]), cloud: "unavailable" })).toBe(false);
        expect(sameAnswer(null, before)).toBe(false);
    });

    it("is false while an instance is stale, whose row says how long ago it was seen", () => {
        const stale = () => answer([agent("A")], { stale: true });
        expect(sameAnswer(stale(), stale())).toBe(false);
    });
});

describe("stableRemoteRows", () => {
    it("gives the rows it had when nothing they show changed", () => {
        const before = rows(answer([agent("A"), agent("B")]));
        expect(stableRemoteRows(before, rows(answer([agent("A"), agent("B")], { seen_at_ms: 9000 })))).toBe(before);
    });

    it("replaces only the row that changed", () => {
        const before = rows(answer([agent("A"), agent("B")]));
        const after = stableRemoteRows(before, rows(answer([agent("A"), agent("B", { line: "writing" })])));
        expect(after[0]).toBe(before[0]);
        expect(after[1].agent.line).toBe("writing");
    });

    it("follows an agent that left or joined, and a section that changed", () => {
        const before = rows(answer([agent("A"), agent("B")]));
        expect(stableRemoteRows(before, rows(answer([agent("B")])))).toEqual([before[1]]);
        expect(stableRemoteRows(before, rows(answer([agent("A"), agent("B"), agent("C")]))).map((r) => r.agent.name)).toEqual(["A", "B", "C"]);
        expect(stableRemoteRows(before, rows(answer([agent("A"), agent("B")], { os: "linux" })))[0].section.platform).toBe("Linux");
    });

    it("replaces a stale row each time, so its age moves on", () => {
        const stale = () => rows(answer([agent("A")], { stale: true }));
        const before = stale();
        expect(stableRemoteRows(before, stale())[0]).not.toBe(before[0]);
    });
});
