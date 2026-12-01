// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Who is watching, grouped by device: each device once, each agent once per device, and "driving" for two minutes
// after a device's last send, by srv's clock.

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/domain-store", () => ({ createDomainStore: () => ({}) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { DRIVING_MS, viewersOf, viewersOfPane } from "./viewing-state";

const NOW = 1_800_000_000_000;
const w = (device_id: string, agent: string, since_ms: number, last_sent_ms?: number) => ({
    device_id,
    device_name: device_id === "c1" ? "Studio Mac" : "Pixel 9",
    device_kind: device_id === "c1" ? "computer" : "phone",
    agent,
    since_ms,
    ...(last_sent_ms === undefined ? {} : { last_sent_ms }),
});

describe("viewersOf", () => {
    it("is empty with nothing loaded or nobody watching", () => {
        expect(viewersOf(null, NOW)).toEqual([]);
        expect(viewersOf({ watching: [], now_ms: NOW }, NOW)).toEqual([]);
    });

    it("lists each device once, the longest watching first, with its agents in the order it opened them", () => {
        const viewers = viewersOf(
            {
                watching: [w("p1", "korp", NOW - 1000), w("c1", "loap", NOW - 5000), w("c1", "agentx", NOW - 9000)],
                now_ms: NOW,
            },
            NOW
        );
        expect(viewers.map((v) => [v.device_name, v.device_kind, v.since_ms])).toEqual([
            ["Studio Mac", "computer", NOW - 9000],
            ["Pixel 9", "phone", NOW - 1000],
        ]);
        expect(viewers[0].agents.map((a) => a.agent)).toEqual(["agentx", "loap"]);
    });

    it("shows an agent watched in two panes of one device once", () => {
        const [viewer] = viewersOf({ watching: [w("c1", "loap", NOW - 10), w("c1", "loap", NOW - 20, NOW - 5)], now_ms: NOW }, NOW);
        expect(viewer.agents).toEqual([{ agent: "loap", since_ms: NOW - 20, driving: true }]);
    });

    it("finds who watches one pane's agent, by the agent's pane, and whether each drives it", () => {
        const viewers = viewersOf(
            {
                watching: [
                    { ...w("c1", "loap", NOW - 10, NOW - 5), block_id: "b-loap" },
                    { ...w("c1", "korp", NOW - 20), block_id: "b-korp" },
                    { ...w("p1", "loap", NOW - 30), block_id: "b-loap" },
                    w("p1", "gone", NOW - 40),
                ],
                now_ms: NOW,
            },
            NOW
        );
        expect(viewersOfPane(viewers, "b-loap")).toEqual([
            { device_id: "p1", device_name: "Pixel 9", device_kind: "phone", driving: false },
            { device_id: "c1", device_name: "Studio Mac", device_kind: "computer", driving: true },
        ]);
        expect(viewersOfPane(viewers, "b-korp").map((v) => [v.device_name, v.driving])).toEqual([["Studio Mac", false]]);
        expect(viewersOfPane(viewers, "b-none")).toEqual([]);
    });

    it("drives for two minutes after the last send, by srv's clock", () => {
        const sent = NOW - 1000;
        const result = { watching: [w("c1", "loap", NOW - 60_000, sent), w("c1", "korp", NOW - 60_000)], now_ms: NOW };
        const at = (srvNow: number) => viewersOf(result, srvNow)[0];
        expect(at(NOW).driving).toBe(true);
        expect(at(NOW).agents.map((a) => [a.agent, a.driving])).toEqual([
            ["korp", false],
            ["loap", true],
        ]);
        expect(at(sent + DRIVING_MS - 1).driving).toBe(true);
        expect(at(sent + DRIVING_MS).driving).toBe(false);
    });
});
