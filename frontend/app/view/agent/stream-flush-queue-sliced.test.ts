// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane's flush queue lands a big backlog in slices (stream-scheduler.ts `FlushFn`): a frame's flush runs for its
 * budget, not until the backlog is gone, so a keystroke is not behind it. These tests drive it through the real
 * scheduler on a fake clock, with a store whose every write costs 1 ms.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocumentNode, ShellNode, ToolLogChunk } from "../../agent-model/types";
import { createStreamFlushQueue, NODES_PER_SLICE, NODES_PER_SLICE_INTERACTING } from "./stream-flush-queue";
import {
    SLICE_BUDGET_IDLE_MS,
    SLICE_BUDGET_INTERACTING_MS,
    __markInputForTests,
    __resetStreamSchedulerForTests,
} from "./stream-scheduler";

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        DockNodeStatusCommand: vi.fn().mockResolvedValue(undefined),
        BackgroundTaskCompletionCommand: vi.fn().mockResolvedValue(undefined),
        AmbientNarrateCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

let frames: FrameRequestCallback[] = [];
let clock = 1000;
function frame(advance = 16): void {
    clock += advance;
    const due = frames;
    frames = [];
    for (const cb of due) cb(clock);
}

beforeEach(() => {
    frames = [];
    clock = 1000;
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
        frames.push(cb);
        return frames.length;
    });
    vi.stubGlobal("cancelAnimationFrame", () => {
        frames = [];
    });
    vi.spyOn(performance, "now").mockImplementation(() => clock);
    __resetStreamSchedulerForTests();
});
afterEach(() => {
    __resetStreamSchedulerForTests();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

/** Each store write takes 1 ms; `events` lists what landed, one entry per node, chunk or shell write, in order. */
function makeModel() {
    const events: string[] = [];
    const framesOf: number[] = [];
    let writes = 0;
    const model = {
        blockId: "block-1",
        dispatchDoc: (c: any) => {
            clock += 1;
            writes++;
            if (c.type === "StreamFlush") {
                for (const n of c.newNodes) events.push(`new:${n.id}`);
                for (const n of c.updatedNodes) events.push(`upd:${n.id}`);
            } else if (c.type === "ToolChunkAppend") events.push(`chunk:${c.toolId}:${c.chunk.text}`);
            else if (c.type === "ShellNodeCreate") events.push(`shell+:${c.node.id}`);
            else if (c.type === "ShellChunkAppend") events.push(`shell:${c.shellId}:${c.chunk.text}`);
            else if (c.type === "ShellStatusUpdate") events.push(`shell-exit:${c.shellId}`);
        },
        dispatchPane: (c: any) => {
            if (c.type === "StreamFlushObserved") framesOf.push(c.addedCount);
        },
    };
    return { model: model as any, events, observed: framesOf, writes: () => writes };
}

const node = (id: string): DocumentNode => ({ type: "markdown", id, content: "hi" }) as DocumentNode;
const chunk = (text: string): ToolLogChunk => ({ kind: "stdout", text, timestamp: 1 }) as unknown as ToolLogChunk;
const shell = (id: string): ShellNode => ({ type: "shell", id }) as unknown as ShellNode;

/** The same pushes, into a queue the test then lands one way or the other. */
function fill(q: ReturnType<typeof createStreamFlushQueue>, nodes: number, chunks: number): void {
    for (let i = 0; i < nodes; i++) q.pushNewNode(node(`n${i}`));
    q.pushUpdatedNode(node("n0"));
    for (let i = 0; i < chunks; i++) q.pushToolChunk("t1", chunk(`c${i}`));
    q.pushShellCreate(shell("s1"));
    for (let i = 0; i < 5; i++) q.pushShellChunk("s1", chunk(`k${i}`));
    q.pushShellExit("s1", "exited" as ShellNode["status"], 0, 1);
}

function landSliced(model: any, nodes: number, chunks: number): number {
    const q = createStreamFlushQueue(model);
    fill(q, nodes, chunks);
    q.scheduleFlush();
    let n = 0;
    while (frames.length > 0 && n < 500) {
        frame();
        n++;
    }
    return n;
}

describe("a pane's flush queue, sliced", () => {
    it("lands exactly what an unsliced flush lands, in the same order (an update goes with the slice that has its node)", () => {
        const whole = makeModel();
        const q = createStreamFlushQueue(whole.model);
        fill(q, 150, 90);
        q.flushNow();

        const sliced = makeModel();
        const framesTaken = landSliced(sliced.model, 150, 90);

        expect(framesTaken).toBeGreaterThan(1);
        const withoutUpdates = (events: string[]) => events.filter((e) => !e.startsWith("upd:"));
        expect(withoutUpdates(sliced.events)).toEqual(withoutUpdates(whole.events));
        expect(sliced.events.filter((e) => e.startsWith("upd:"))).toEqual(whole.events.filter((e) => e.startsWith("upd:")));
        expect(sliced.events.indexOf("upd:n0")).toBeGreaterThan(sliced.events.indexOf("new:n0"));
        expect(sliced.events).toHaveLength(150 + 1 + 90 + 1 + 5 + 1);
    });

    it(`no frame's flush runs for much more than its ${SLICE_BUDGET_IDLE_MS} ms slice, however big the backlog`, () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        fill(q, 40, 400);
        q.scheduleFlush();
        const longest: number[] = [];
        while (frames.length > 0) {
            const before = clock + 16;
            frame();
            longest.push(clock - before);
        }
        expect(longest.length).toBeGreaterThan(5);
        // The slice is checked after each write, so a frame overruns by at most the one write it was in.
        expect(Math.max(...longest)).toBeLessThanOrEqual(SLICE_BUDGET_IDLE_MS + 2);
    });

    it(`takes a smaller slice while the user is typing (${SLICE_BUDGET_INTERACTING_MS} ms)`, () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        fill(q, 6, 300);
        q.scheduleFlush();
        __markInputForTests();
        const before = clock + 16;
        frame();
        expect(clock - before).toBeLessThanOrEqual(SLICE_BUDGET_INTERACTING_MS + 2);
        expect(q.hasPendingNewOrUpdated()).toBe(false); // the nodes were first and fit the slice
    });

    it(`lands new nodes ${NODES_PER_SLICE} at a time, and no tool chunk before every new node is in`, () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        fill(q, NODES_PER_SLICE * 3, 20);
        q.scheduleFlush();
        frame();
        expect(m.observed[0]).toBe(NODES_PER_SLICE);
        expect(m.events.some((e) => e.startsWith("chunk:"))).toBe(false);
        expect(q.hasPendingNewOrUpdated()).toBe(true);
        frame();
        expect(m.events.some((e) => e.startsWith("chunk:"))).toBe(false);
        frame();
        // The update of n0 went with the slice that had n0; the chunks begin after the last new node.
        expect(m.events.indexOf("upd:n0")).toBeGreaterThan(m.events.indexOf("new:n0"));
        expect(m.events.indexOf("upd:n0")).toBeLessThan(m.events.indexOf(`new:n${NODES_PER_SLICE}`));
        expect(m.events.indexOf("chunk:t1:c0")).toBeGreaterThan(m.events.indexOf(`new:n${NODES_PER_SLICE * 3 - 1}`));
    });

    it("what is pushed between slices lands after what was already waiting", () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        for (let i = 0; i < 20; i++) q.pushToolChunk("t1", chunk(`a${i}`));
        q.scheduleFlush();
        __markInputForTests();
        frame(); // one interacting slice: part of the chunks
        for (let i = 0; i < 3; i++) q.pushToolChunk("t1", chunk(`b${i}`));
        q.scheduleFlush();
        while (frames.length > 0) {
            clock += 200; // out of the interaction window
            frame();
        }
        const chunks = m.events.filter((e) => e.startsWith("chunk:")).map((e) => e.split(":")[2]);
        expect(chunks).toEqual([...Array.from({ length: 20 }, (_, i) => `a${i}`), "b0", "b1", "b2"]);
    });

    it("flushNow lands everything at once, and leaves nothing for the scheduler", () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        fill(q, 200, 200);
        q.scheduleFlush();
        q.flushNow();
        expect(m.events).toHaveLength(200 + 1 + 200 + 1 + 5 + 1);
        frame();
        expect(m.events).toHaveLength(200 + 1 + 200 + 1 + 5 + 1);
    });

    it("a small flush is one write set in one frame, as before", () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        fill(q, 3, 2);
        q.scheduleFlush();
        frame();
        expect(frames).toHaveLength(0);
        expect(m.events).toHaveLength(3 + 1 + 2 + 1 + 5 + 1);
    });
});

describe("a pane's flush queue, sliced further", () => {
    it(`lands only ${NODES_PER_SLICE_INTERACTING} new nodes a slice while the user is typing`, () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        fill(q, 100, 0);
        q.scheduleFlush();
        __markInputForTests();
        frame();
        expect(m.observed[0]).toBe(NODES_PER_SLICE_INTERACTING);
        expect(q.hasPendingNewOrUpdated()).toBe(true);
    });

    it("slices the updates too, after the last new node, and chunks wait behind them", () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        for (let i = 0; i < 200; i++) q.pushUpdatedNode(node(`u${i}`));
        q.pushToolChunk("t1", chunk("c0"));
        q.scheduleFlush();
        frame();
        expect(m.events.filter((e) => e.startsWith("upd:"))).toHaveLength(NODES_PER_SLICE);
        expect(m.events.some((e) => e.startsWith("chunk:"))).toBe(false);
        let n = 0;
        while (frames.length > 0 && n++ < 20) frame();
        expect(m.events.filter((e) => e.startsWith("upd:"))).toHaveLength(200);
        expect(m.events.indexOf("chunk:t1:c0")).toBeGreaterThan(m.events.lastIndexOf("upd:u199") - 1);
    });

    it("flushNow given a slice lands a slice and asks the scheduler for the rest", () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        fill(q, 40, 400);
        let budget = 10;
        q.flushNow(() => --budget <= 0);
        expect(m.events.length).toBeLessThan(40 + 1 + 400 + 1 + 5 + 1);
        expect(frames.length).toBe(1); // the rest is requested
        let n = 0;
        while (frames.length > 0 && n++ < 100) frame();
        expect(m.events).toHaveLength(40 + 1 + 400 + 1 + 5 + 1);
    });
});

describe("a hidden pane's flush queue, sliced", () => {
    it("the slices after the first are due at once, not a hidden-rate delay apart", () => {
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
        try {
            const m = makeModel();
            const q = createStreamFlushQueue(m.model, () => "hidden");
            fill(q, 40, 400);
            q.scheduleFlush();
            clock += 300;
            vi.advanceTimersByTime(300);
            frame(0);
            expect(m.events.length).toBeGreaterThan(0);
            expect(m.events.length).toBeLessThan(40 + 1 + 400 + 1 + 5 + 1);
            // Only frames are armed (no timer fires here): had a slice waited the hidden rate's delay, the loop would stop early.
            let n = 0;
            while (frames.length > 0 && n++ < 100) frame();
            expect(m.events).toHaveLength(40 + 1 + 400 + 1 + 5 + 1);
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("updates in a sliced flush", () => {
    it("an update of a node already in the document goes with the first slice, with a boundary that may retire it", () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        for (let i = 0; i < NODES_PER_SLICE * 2; i++) q.pushNewNode(node(`n${i}`));
        q.pushUpdatedNode(node("old-tool"));
        q.scheduleFlush();
        frame();
        expect(m.events.indexOf("upd:old-tool")).toBeGreaterThan(m.events.indexOf("new:n0"));
        expect(m.events.indexOf("upd:old-tool")).toBeGreaterThan(-1); // in slice one, not after the last new node
        expect(m.events.includes(`new:n${NODES_PER_SLICE * 2 - 1}`)).toBe(false);
    });

    it("an update of a node still to come waits for it, and so does a later update of the same node", () => {
        const m = makeModel();
        const q = createStreamFlushQueue(m.model);
        for (let i = 0; i < NODES_PER_SLICE * 2; i++) q.pushNewNode(node(`n${i}`));
        const late = `n${NODES_PER_SLICE + 5}`;
        q.pushUpdatedNode(node(late));
        q.pushUpdatedNode(node("other"));
        q.pushUpdatedNode(node(late));
        q.scheduleFlush();
        frame();
        expect(m.events.includes(`upd:${late}`)).toBe(false);
        expect(m.events.includes("upd:other")).toBe(true);
        let n = 0;
        while (frames.length > 0 && n++ < 20) frame();
        const lateAt = m.events.map((e, i) => (e === `upd:${late}` ? i : -1)).filter((i) => i >= 0);
        expect(lateAt).toHaveLength(2);
        expect(lateAt[0]).toBeGreaterThan(m.events.indexOf(`new:${late}`));
    });
});
