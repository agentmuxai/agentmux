// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/auth-headers", () => ({ authHeaders: () => ({}) }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://srv" }));

import type { AtlasAgent, AtlasGraph } from "./atlas-graph";
import { noteUnread, PEER_REFRESH_MS, PEER_SOON_MS, peerTasksOf, peerWorkOf, readPeerTasks, readUnread, usePeerTasks } from "./atlas-peer-tasks";

const LAB = "lan:lab-1#0a1b2c3d/stable";

const line = (num: number, over: Record<string, unknown> = {}) => ({ num, title: `Task ${num}`, column: "progress", held: true, ...over });
const answer = (tasks: unknown[], total = tasks.length, asking = false) => ({ machines: { [LAB]: [{ agent: "Cy", total, tasks }] }, asking });
const cy = (over: Partial<AtlasAgent> = {}) => ({ key: "remote:cy", name: "cy", machine: LAB, remote: true, stale: false, ...over }) as AtlasAgent;

describe("what another computer says of its agents' tasks", () => {
    it("is found by the agent's machine and name, and none of it is a link into this board", () => {
        const peers = readPeerTasks(answer([line(5, { pr_url: "https://github.com/o/r/pull/70" }), line(6, { held: false, column: "backlog" })], 9) as never);
        const theirs = peerTasksOf(cy(), peers)!;
        expect(theirs.total).toBe(9);
        expect(theirs.tasks).toEqual([
            { num: 5, title: "Task 5", pr: { url: "https://github.com/o/r/pull/70", label: "#70" }, column: "progress", held: true, elsewhere: true },
            { num: 6, title: "Task 6", pr: null, column: "backlog", held: false, elsewhere: true },
        ]);
        expect(peerWorkOf(cy(), peers)).toEqual({ repo: null, branch: null, tasks: theirs.tasks, more: 7 });
        expect(peerTasksOf(cy({ machine: "lan:other#1/stable" }), peers)).toBeNull();
        expect(peerTasksOf(cy({ name: "Dee" }), peers)).toBeNull();
    });

    it("is not shown for a computer that has not been seen lately", () => {
        expect(peerTasksOf(cy({ stale: true }), readPeerTasks(answer([line(5)]) as never))).toBeNull();
    });

    it("reads a column this build does not know as one that waits, and no answer as nothing", () => {
        const peers = readPeerTasks(answer([line(5, { column: "a-new-one" })]) as never);
        expect(peerTasksOf(cy(), peers)!.tasks[0].column).toBe("backlog");
        expect(readPeerTasks(null).size).toBe(0);
    });
});

describe("a computer whose tasks can't be shown", () => {
    const region = (key: string, over: Record<string, unknown> = {}) => ({ key, title: key, badge: "LAN", shown: [cy()], folded: [], orphans: [], ...over });
    const graph = (...regions: unknown[]) => ({ regions, edges: [], alsoEdges: [] }) as unknown as AtlasGraph;
    const notes = (g: AtlasGraph) => g.regions.map((r) => r.note);

    it("says why in its own note, after what is there already", () => {
        const unread = readUnread({ unread: { a: "no_answer", b: "outdated", c: "refused", d: "outdated", f: "not_asked", g: "clock" } });
        const got = noteUnread(graph(region("a"), region("b"), region("c", { note: "Docker is off" }), region("e"), region("f"), region("g")), unread);
        expect(notes(got)).toEqual([
            "tasks not shown: it isn't answering",
            "tasks not shown: update AgentMux on it",
            "Docker is off · tasks not shown: it refused",
            undefined,
            "tasks not shown: this computer couldn't ask it",
            "tasks not shown: its clock and this computer's differ",
        ]);
    });

    it("says nothing for one with no agent on the map, nor for a reason this build does not know, and the map stays the same one", () => {
        const g = graph(region("a", { shown: [] }), region("b"));
        expect(noteUnread(g, readUnread({ unread: { a: "no_answer", b: "a-new-one" } }))).toBe(g);
        expect(noteUnread(g, readUnread(null))).toBe(g);
    });
});

describe("asking srv for them", () => {
    let said: unknown;
    let fetched: ReturnType<typeof vi.fn>;
    beforeEach(() => {
        vi.useFakeTimers();
        said = answer([line(5)]);
        fetched = vi.fn(async () => (said ? { ok: true, json: async () => structuredClone(said) } : { ok: false }));
        vi.stubGlobal("fetch", fetched);
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.unstubAllGlobals();
    });

    function mount(open: boolean) {
        const [looking, setLooking] = createSignal(open);
        let got!: ReturnType<typeof usePeerTasks>;
        const dispose = createRoot((d) => {
            got = usePeerTasks(looking);
            return d;
        });
        return { peers: got.tasks, unread: got.unread, setLooking, dispose };
    }
    const after = (ms: number) => vi.advanceTimersByTimeAsync(ms);

    it("asks only while the map is on screen, and drops what it knew when it is not", async () => {
        const { peers, setLooking, dispose } = mount(false);
        await after(5 * PEER_REFRESH_MS);
        expect(fetched).not.toHaveBeenCalled();
        setLooking(true);
        await after(0);
        expect(fetched).toHaveBeenCalledWith("http://srv/api/v1/peer-tasks", { headers: {} });
        expect(peers().has(LAB)).toBe(true);
        setLooking(false);
        expect(peers().size).toBe(0);
        await after(5 * PEER_REFRESH_MS);
        expect(fetched).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("asks again soon while a computer has still to answer, else every quarter of a minute", async () => {
        said = { machines: {}, asking: true };
        const { peers, dispose } = mount(true);
        await after(0);
        expect(peers().size).toBe(0);
        said = answer([line(5)]);
        await after(PEER_SOON_MS);
        expect(fetched).toHaveBeenCalledTimes(2);
        expect(peers().has(LAB)).toBe(true);
        await after(PEER_REFRESH_MS - 1);
        expect(fetched).toHaveBeenCalledTimes(2);
        await after(1);
        expect(fetched).toHaveBeenCalledTimes(3);
        dispose();
        await after(5 * PEER_REFRESH_MS);
        expect(fetched).toHaveBeenCalledTimes(3);
    });

    it("keeps nothing of a computer that is no longer in the answer, and changes nothing when the answer is the same", async () => {
        const { peers, dispose } = mount(true);
        await after(0);
        const first = peers();
        await after(PEER_REFRESH_MS);
        expect(peers()).toBe(first);
        said = { machines: {}, asking: false };
        await after(PEER_REFRESH_MS);
        expect(peers().size).toBe(0);
        dispose();
    });

    it("tells a computer that stopped answering from one that answers, until it answers again or the map is left", async () => {
        const { peers, unread, setLooking, dispose } = mount(true);
        await after(0);
        expect(unread().size).toBe(0);
        said = { machines: {}, unread: { [LAB]: "no_answer" }, asking: false };
        await after(PEER_REFRESH_MS);
        expect([peers().size, unread().get(LAB)]).toEqual([0, "no_answer"]);
        said = answer([line(5)]);
        await after(PEER_REFRESH_MS);
        expect([peers().has(LAB), unread().size]).toEqual([true, 0]);
        said = { machines: {}, unread: { [LAB]: "outdated" }, asking: false };
        await after(PEER_REFRESH_MS);
        setLooking(false);
        expect(unread().size).toBe(0);
        dispose();
    });

    it("shows nothing when srv is older than the route", async () => {
        const { peers, dispose } = mount(true);
        await after(0);
        said = null;
        await after(PEER_REFRESH_MS);
        expect(peers().size).toBe(0);
        dispose();
    });
});
