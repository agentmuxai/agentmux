// Copyright 2026, AgentMux Corp.
//
// The main thread's side of the layout worker: one lazily started worker, requests
// answered by id, and a superseded request dropped when a newer layout is asked for
// (a resize drag asks often; only the newest answer is wanted).
//
// Behind a flag for now: PR2 of the wrapping-layout order lands the engine unwired
// (the canvas still draws stored positions), and the Auto mode that consumes it
// flips `elkLayoutEnabled` when it lands. While disabled, `layoutGraphInWorker`
// resolves null and no worker is ever started — the elkjs bundle is loaded on first
// use, not at app start.

import type { LayoutGraphInput, LayoutGraphResult } from "./drone-layout";

/** The flag: the canvas consumes worker layouts only once Auto mode lands (PR3). */
export const elkLayoutEnabled = false;

interface LayoutResponse {
    id: number;
    result?: LayoutGraphResult;
    error?: string;
}

let worker: Worker | null = null;
let nextId = 1;
const pending = new Map<number, { resolve: (r: LayoutGraphResult | null) => void }>();

function ensureWorker(): Worker {
    if (!worker) {
        worker = new Worker(new URL("./drone-layout-worker.ts", import.meta.url), { type: "module" });
        worker.onmessage = (e: MessageEvent<LayoutResponse>) => {
            const { id, result } = e.data;
            const waiter = pending.get(id);
            if (!waiter) return;
            pending.delete(id);
            waiter.resolve(result ?? null);
        };
        worker.onerror = () => {
            // A failed worker answers nobody: release every waiter with null rather
            // than leaving the caller hanging.
            for (const waiter of pending.values()) waiter.resolve(null);
            pending.clear();
            worker = null;
        };
    }
    return worker;
}

/** Lay out a graph in the worker. Null when the flag is off, the worker fails, or a newer request superseded this one. */
export function layoutGraphInWorker(input: LayoutGraphInput): Promise<LayoutGraphResult | null> {
    if (!elkLayoutEnabled) return Promise.resolve(null);
    // Only the newest layout matters: release older waiters before asking again.
    for (const waiter of pending.values()) waiter.resolve(null);
    pending.clear();
    const id = nextId++;
    const w = ensureWorker();
    return new Promise((resolve) => {
        pending.set(id, { resolve });
        w.postMessage({ id, input });
    });
}
