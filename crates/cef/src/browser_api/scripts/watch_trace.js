// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Watch's tracer (watch.rs): the condition of a breakpoint on one of the page's functions that scroll or focus. It tells the host
// which element the call is on and who called, and is always false, so the page never pauses. `HOW`, `SEND` and `NAME` are put in
// by the host.
(() => {
    try {
        SEND(JSON.stringify([HOW, NAME(this), String(new Error().stack).slice(0, 4000)]));
    } catch {
        // The page goes on.
    }
    return false;
})()
