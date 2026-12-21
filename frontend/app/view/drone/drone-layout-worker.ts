// Copyright 2026, AgentMux Corp.
//
// The layout worker: runs ELK (elkjs) off the main thread, loaded on first use. The
// main thread talks to it through drone-layout-runner.ts; this file only receives a
// layout request, runs the pure core from drone-layout.ts, and posts the result back.

import ELK from "elkjs/lib/elk.bundled.js";
import { layoutGraph, type LayoutGraphInput, type LayoutGraphResult } from "./drone-layout";

const elk = new ELK();

interface LayoutRequest {
    id: number;
    scope: string;
    input: LayoutGraphInput;
}

interface LayoutResponse {
    id: number;
    scope: string;
    result?: LayoutGraphResult;
    error?: string;
}

// Minimal worker-global shape, spelled out so this file needs no webworker lib types
// alongside the app's DOM ones.
const ctx = self as unknown as {
    onmessage: ((e: MessageEvent<LayoutRequest>) => void) | null;
    postMessage(message: LayoutResponse): void;
};

ctx.onmessage = (e) => {
    const { id, scope, input } = e.data;
    layoutGraph(elk, input).then(
        (result) => ctx.postMessage({ id, scope, result }),
        (err: unknown) => ctx.postMessage({ id, scope, error: err instanceof Error ? err.message : String(err) }),
    );
};
