// Copyright 2026, AgentMux Corp.
//
// The main thread's side of the layout worker: one lazily started worker, requests
// answered by id, and a superseded request dropped when a newer layout is asked for
// (a resize drag asks often; only the newest answer is wanted).
//
// Behind a flag: PR2 of the wrapping-layout order landed the engine unwired, and
// the Auto mode that consumes it (PR3) flips `elkLayoutEnabled` on. While disabled,
// `layoutGraphInWorker` resolves null and no worker is ever started — the elkjs
// bundle is loaded on first use, not at app start. Manual mode never asks, so a
// hand-placed graph pays nothing for the engine existing.

import type { LayoutGraphInput, LayoutGraphResult } from "./drone-layout";

/** The flag: the canvas consumes worker layouts in Auto mode (PR3). Off would mean no derived positions ever arrive. */
export const elkLayoutEnabled = true;

interface LayoutResponse {
    id: number;
    /** The requesting canvas's scope, echoed back so panes never answer each other's asks. */
    scope: string;
    result?: LayoutGraphResult;
    error?: string;
}

let worker: Worker | null = null;
let nextId = 1;
const pending = new Map<string, { resolve: (r: LayoutGraphResult | null) => void }>();

function ensureWorker(): Worker {
    if (!worker) {
        worker = new Worker(new URL("./drone-layout-worker.ts", import.meta.url), { type: "module" });
        worker.onmessage = (e: MessageEvent<LayoutResponse>) => {
            const { id, scope, result } = e.data;
            const key = `${scope}#${id}`;
            const waiter = pending.get(key);
            if (!waiter) return;
            pending.delete(key);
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

/**
 * Lay out a graph in the worker. Null when the flag is off, the worker fails, or a newer
 * request superseded this one. `scope` names the asking canvas (a pane's block id): a
 * newer ask supersedes only the same scope's waiting asks, so two Drone panes laying out
 * at once never cancel each other — the worker answers each under its own scope.
 */
export function layoutGraphInWorker(input: LayoutGraphInput, scope = ""): Promise<LayoutGraphResult | null> {
    if (!elkLayoutEnabled) return Promise.resolve(null);
    // Only this scope's newest layout matters: release its older waiters before asking again.
    for (const [key, waiter] of pending) {
        if (key.startsWith(`${scope}#`)) {
            waiter.resolve(null);
            pending.delete(key);
        }
    }
    const id = nextId++;
    let w: Worker;
    try {
        w = ensureWorker();
    } catch {
        // No worker available (a failed construction): answer null like a failed worker does.
        return Promise.resolve(null);
    }
    return new Promise((resolve) => {
        pending.set(`${scope}#${id}`, { resolve });
        w.postMessage({ id, scope, input });
    });
}
