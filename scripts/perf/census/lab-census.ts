// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// LAB ONLY, never shipped: the reactive half of the re-run census (scripts/perf/rerun-census.mjs). census/install.mjs copies this file to
// frontend/lab-census.ts and imports it first in frontend/bootstrap.ts, so it runs before any computation exists; install.mjs --remove  comment-hygiene: allow
// takes both out. It counts, per lab phase, how often each Solid computation re-executes (a component, a memo, an effect) and how often
// each signal is written, keyed by what it is and the nearest component that owns it. Counting slows the page: a census run is a count,
// never a timing. It does nothing unless the lab's page script made `window.__census`.

import { DEV } from "solid-js";

type Bump = (group: string, key: string, n?: number) => void;
type Node = {
    fn?: (v: unknown) => unknown;
    owner?: Node | null;
    component?: { name?: string };
    name?: string;
    pure?: boolean;
    user?: boolean;
    graph?: Node | null;
    value?: unknown;
};

const bump: Bump | undefined = (window as unknown as { __census?: { bump: Bump } }).__census?.bump;

/** The nearest component above a node, by name. */
function componentOf(node: Node | null | undefined): string {
    for (let p = node, depth = 0; p && depth < 40; p = p.owner, depth++) {
        if (p.component) return p.component.name || "(anonymous component)";
    }
    return "(no component)";
}

/** What a computation is: a component's own render, a memo or computed (pure), an effect (user), or a render effect. */
function kindOf(c: Node): string {
    if (c.component) return "component";
    if (c.pure) return "memo";
    return c.user ? "effect" : "render-effect";
}

if (bump && DEV?.hooks) {
    const created = new WeakSet<object>();
    DEV.hooks.afterCreateOwner = (owner: unknown) => {
        const c = owner as Node;
        if (typeof c.fn !== "function" || created.has(c)) return;
        created.add(c);
        const run = c.fn;
        const site = ` ${String(run).replace(/\s+/g, " ").slice(0, 70)}`;
        // One key per kind, component and source site (the function's first characters, which name the call site once compiled). It is
        // made at the first run, not here: a component's own computation gets its `component` field just after this hook.
        let key = "";
        c.fn = function (this: unknown, v: unknown) {
            if (key === "") key = `${kindOf(c)}@${componentOf(c.component ? c : c.owner)}${c.component ? "" : site}`;
            else bump("solidRerun", key);
            return run.call(this, v);
        };
    };
    DEV.hooks.afterCreateSignal = (signal: unknown) => {
        const s = signal as Node;
        const key = `signal${s.name ? ` ${s.name}` : ""}@${componentOf(s.graph)}`;
        let value = s.value;
        Object.defineProperty(s, "value", {
            configurable: true,
            enumerable: true,
            get: () => value,
            set: (next: unknown) => {
                bump("solidWrite", key);
                value = next;
            },
        });
    };
}
