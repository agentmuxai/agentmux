// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * When Atlas's map is made again (agent/typing-pace.ts): outside the event that changed an agent, once for a burst,
 * after a pause while the person types and never later than the limit; at once for the person's own filter.
 */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const world = vi.hoisted(() => ({ swarm: null as unknown }));
vi.mock("../swarm/swarm-agent-list", () => ({ useSwarmAgents: () => world.swarm }));
vi.mock("../swarm/swarm-seats", () => ({ useSwarmSeats: () => ({ info: () => new Map() }) }));
vi.mock("@/app/store/container-status-live", () => ({
    sharedContainerStatus: () => ({ containers: () => [], runtime: () => ({ available: true, at_ms: 1 }) }),
}));
vi.mock("./atlas-flow-store", () => ({ useAtlasFlows: () => ({ flows: () => [] }) }));

import { __markInputForTests, __resetStreamSchedulerForTests } from "../agent/stream-scheduler";
import { MAX_HOLD_MS, PACE_MS, TYPING_PAUSE_MS } from "../agent/typing-pace";
import { useAtlasData } from "./atlas-model";

const row = (name: string) => ({ section: { key: "lab", stale: false }, agent: { name, status: "idle" } });
const run = (ms: number) => vi.advanceTimersByTimeAsync(ms);

/** The map's data over a Swarm whose other-instance rows the test sets; `builds` counts the times it was made. */
function rig() {
    const [rows, setRows] = createSignal([row("one")]);
    const [query, setQuery] = createSignal({ words: [] as string[] });
    const builds = { n: 0 };
    world.swarm = {
        keyedRows: () => (builds.n++, []),
        stopped: () => [],
        remote: rows,
        filter: { shown: () => null, stopped: () => [], query },
    };
    let dispose = () => {};
    const data = createRoot((d) => {
        dispose = d;
        return useAtlasData({ otherInstancesAtom: () => null } as never, { visibility: () => "active" } as never);
    });
    const names = () => [...data.agents().values()].map((a) => a.name);
    return { data, names, builds, dispose, setQuery, add: (name: string) => setRows((all) => [...all, row(name)]) };
}

beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(performance, "now").mockImplementation(() => Date.now());
    __resetStreamSchedulerForTests();
});
afterEach(() => {
    __resetStreamSchedulerForTests();
    vi.restoreAllMocks();
    vi.useRealTimers();
});

describe("when Atlas's map is made again", () => {
    it("is not made inside the change, and is made once for a burst of them", async () => {
        const map = rig();
        const before = map.data.graph();
        const builds = map.builds.n;
        for (const name of ["two", "three", "four"]) map.add(name);
        expect(map.data.graph()).toBe(before);
        expect(map.builds.n).toBe(builds);
        await run(0);
        expect(map.names()).toEqual(["one", "two", "three", "four"]);
        expect(map.builds.n).toBe(builds + 1);
        map.dispose();
    });

    it("leaves PACE_MS between two of them while changes keep coming", async () => {
        const map = rig();
        map.add("two");
        await run(0);
        map.add("three");
        await run(PACE_MS - 1);
        expect(map.names()).toEqual(["one", "two"]);
        await run(1);
        expect(map.names()).toEqual(["one", "two", "three"]);
        map.dispose();
    });

    it("waits for a pause while the person types", async () => {
        const map = rig();
        __markInputForTests();
        map.add("two");
        await run(TYPING_PAUSE_MS - 1);
        expect(map.names()).toEqual(["one"]);
        await run(1);
        expect(map.names()).toEqual(["one", "two"]);
        map.dispose();
    });

    it("waits no longer than the limit under typing that never pauses", async () => {
        const map = rig();
        __markInputForTests();
        map.add("two");
        for (let at = 100; at < MAX_HOLD_MS; at += 100) {
            await run(100);
            __markInputForTests();
        }
        expect(map.names()).toEqual(["one"]);
        await run(100);
        expect(map.names()).toEqual(["one", "two"]);
        map.dispose();
    });

    it("applies the person's filter at once, typing or not", async () => {
        const map = rig();
        const before = map.data.graph();
        __markInputForTests();
        map.setQuery({ words: ["one"] });
        expect(map.data.graph()).not.toBe(before);
        map.dispose();
    });
});
