// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// `WpsEvent` is checked against the backend's source, so an event name can't
// drift between the two, and no subscription spells one by hand.

import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { WpsEvent } from "./mps-events";

const repoRoot = resolve(__dirname, "../../..");

function walk(dir: string, keep: (file: string) => boolean, out: string[] = []): string[] {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
        if (e.name === "target" || e.name === "node_modules") continue;
        const f = join(dir, e.name);
        if (e.isDirectory()) walk(f, keep, out);
        else if (keep(f)) out.push(f);
    }
    return out;
}

const names = new Set<string>(Object.values(WpsEvent));

/** Events the frontend publishes itself, through srv's broker. */
const PUBLISHED_BY_THE_FRONTEND = new Set<string>([WpsEvent.SingletonClaim]);

// The two scans below read every Rust or TypeScript source file in the tree. On a busy CI runner,
// with the vitest shards running side by side, that took more than the default 5 s: twice on
// 2026-12-16 it timed out in the merge queue, which sent the pull request out of the queue.
// Give them room, so a slow runner does not fail a good change.
const SCAN_TIMEOUT_MS = 60_000;

describe("WpsEvent", () => {
    it("has every EVENT_* name mps.rs declares", () => {
        const rust = readFileSync(resolve(repoRoot, "crates/srv-core/src/backend/mps.rs"), "utf8");
        const declared = [...rust.matchAll(/pub const EVENT_\w+: &str = "([^"]+)";/g)].map((m) => m[1]);
        expect(declared.length).toBeGreaterThan(20);
        expect(declared.filter((n) => !names.has(n))).toEqual([]);
    });

    it(
        "names only events the backend publishes (srv, cef, bashwrap, …)",
        () => {
            // Each source file is read once and checked on its own, and the scan stops when every
            // name has been found, instead of joining the whole backend into one string first.
            const missing = new Set([...names].filter((n) => !PUBLISHED_BY_THE_FRONTEND.has(n)));
            for (const f of walk(resolve(repoRoot, "crates"), (f) => f.endsWith(".rs"))) {
                if (missing.size === 0) break;
                const source = readFileSync(f, "utf8");
                for (const n of missing) if (source.includes(`"${n}"`)) missing.delete(n);
            }
            expect([...missing]).toEqual([]);
        },
        SCAN_TIMEOUT_MS
    );

    it(
        "is where every event name is spelled: no subscription or event constant elsewhere has its own",
        () => {
            const files = walk(resolve(repoRoot, "frontend/app"), (f) => /\.tsx?$/.test(f) && !/\.test\.tsx?$/.test(f) && !f.endsWith("mps-events.ts"));
            // As `eventType`, or as a constant named for an event. A template string
            // naming one object's event (`dronerun:${id}`) is fine.
            const literal = /(?:eventType:|const \w*EVENT\w*\s*=)\s*(?:"([^"]+)"|'([^']+)'|`([^`$]+)`)/g;
            const raw = files.flatMap((f) =>
                [...readFileSync(f, "utf8").matchAll(literal)].map((m) => `${f.slice(repoRoot.length + 1)}: ${m[1] ?? m[2] ?? m[3]}`)
            );
            expect(raw).toEqual([]);
        },
        SCAN_TIMEOUT_MS
    );
});
