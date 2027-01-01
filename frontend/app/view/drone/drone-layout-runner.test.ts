// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The layout runner's request scoping: a newer layout ask supersedes only its own canvas's
 * waiting asks. Two Drone panes laying out at once must never cancel each other (the pending
 * map is module-global, so answers are matched by the asking pane's scope, echoed by the
 * worker). A fake Worker stands in for the real one.
 */

import { afterEach, describe, expect, it, vi } from "vitest";

import type { LayoutGraphInput, LayoutGraphResult } from "./drone-layout";

interface Ask {
    id: number;
    scope: string;
    input: LayoutGraphInput;
}

class FakeWorker {
    static instances: FakeWorker[] = [];
    asks: Ask[] = [];
    onmessage: ((e: { data: { id: number; scope: string; result?: LayoutGraphResult } }) => void) | null = null;
    onerror: (() => void) | null = null;

    constructor() {
        FakeWorker.instances.push(this);
    }

    postMessage(msg: Ask): void {
        this.asks.push(msg);
    }

    answer(ask: Ask, result: LayoutGraphResult): void {
        this.onmessage?.({ data: { id: ask.id, scope: ask.scope, result } });
    }
}

const input = (width: number): LayoutGraphInput => ({ nodes: [{ id: "a" }], edges: [], tile: { width: 144, height: 76 }, wrapWidth: width });
const result = (width: number): LayoutGraphResult => ({ positions: { a: { x: width, y: 0 } }, bands: { a: 0 }, bends: {}, loopEdgeIds: [], width, height: 76 });

afterEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
});

describe("layoutGraphInWorker scoping", () => {
    it("supersedes only the same scope's waiting ask; another pane's ask still answers", async () => {
        vi.stubGlobal("Worker", FakeWorker);
        const { layoutGraphInWorker } = await import("./drone-layout-runner");

        const a1 = layoutGraphInWorker(input(100), "pane-a");
        const b1 = layoutGraphInWorker(input(200), "pane-b");
        const a2 = layoutGraphInWorker(input(300), "pane-a");

        // pane-a's first ask was superseded by its second; pane-b's is untouched.
        await expect(a1).resolves.toBeNull();

        const worker = FakeWorker.instances[0];
        expect(worker.asks.map((a) => a.scope)).toEqual(["pane-a", "pane-b", "pane-a"]);
        worker.answer(worker.asks[1], result(200));
        worker.answer(worker.asks[2], result(300));

        await expect(b1).resolves.toEqual(result(200));
        await expect(a2).resolves.toEqual(result(300));
    });

    it("answers null when the worker cannot be constructed", async () => {
        vi.stubGlobal(
            "Worker",
            class {
                constructor() {
                    throw new Error("no workers here");
                }
            }
        );
        const { layoutGraphInWorker } = await import("./drone-layout-runner");
        await expect(layoutGraphInWorker(input(100), "pane-a")).resolves.toBeNull();
    });
});
