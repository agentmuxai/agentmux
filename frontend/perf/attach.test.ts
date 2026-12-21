// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { createCensus, labelOf } from "./census";
import { censusGroup, framesGroup, groupsAsked, recordOf, snapshot, startAttachApi, tidy, typingGroup, ATTACH_GROUPS } from "./attach";
import { createTypingProbe } from "./typing-probe";
import type { LongFrame } from "./long-frames";

afterEach(() => {
    document.body.innerHTML = "";
});

/** Every field name a snapshot may carry. A new field fails the walk below until it is added here on purpose. */
const ALLOWED_FIELDS = new Set([
    "schema", "taken_at_ms", "groups",
    // frames
    "frames", "window_ms", "ever_ms", "count", "total_ms", "worst_ms", "by_cause", "latest", "ago_ms", "duration_ms", "blocking_ms", "script_ms", "render_ms", "other_ms", "cause", "slowest_scripts", "invoker_type", "function", "file",
    // typing
    "typing", "running", "current_window_ms", "current", "previous_window", "probe_ms_per_key", "since_last_key_ms", "surface", "keys", "median_ms", "p95_ms", "p99_ms", "stalls_100ms", "stalls_250ms", "stall_causes",
    // census
    "census", "sampled_keys", "panes", "mutations_sampled", "rows", "group", "name", "per_key", "suspect",
    // ipc
    "ipc", "long_tasks", "long_tasks_last_5s", "interactions", "kind", "ipc_slowest_by_p95", "command", "p50_ms", "max_ms",
    // page
    "page", "collections", "owners", "items", "largest_owner_items", "dom_nodes", "js_heap_used_bytes", "js_heap_total_bytes", "visible", "focused", "uptime_ms",
    // the fixed classes a count may be keyed by (frame causes, stall causes)
    "forced-layout", "ws-message", "frame-callback", "script", "render", "other-task", "late-frame", "other", "unknown",
    // the typing surfaces
    "composer", "terminal", "editor", "palette", "address-bar", "input", "text",
]);

/** The field names of a value, through every object and list. */
function fieldNames(v: unknown, into: Set<string> = new Set()): Set<string> {
    if (Array.isArray(v)) v.forEach((x) => fieldNames(x, into));
    else if (v && typeof v === "object") {
        for (const [k, x] of Object.entries(v)) {
            into.add(k);
            fieldNames(x, into);
        }
    }
    return into;
}

const frame = (over: Partial<LongFrame> = {}): LongFrame => ({ startTime: 1000, duration: 120, blockingDuration: 70, renderStart: 1100, styleAndLayoutStart: 1110, ...over });

describe("tidy", () => {
    it("keeps identifier characters and turns anything else into _", () => {
        expect(tidy("onclick")).toBe("onclick");
        expect(tidy("div.pane-view")).toBe("div.pane-view");
        expect(tidy('a b"c=d/e\\f(g)')).toBe("a_b_c_d_e_f_g_");
        expect(tidy(undefined)).toBe("");
        expect(tidy("x".repeat(200)).length).toBe(48);
    });
});

describe("groups asked for", () => {
    it("takes the known names in the schema's order, and all when none is named", () => {
        expect(groupsAsked(["page", "frames"])).toEqual(["frames", "page"]);
        expect(groupsAsked(["nope", 3])).toEqual([...ATTACH_GROUPS]);
        expect(groupsAsked(undefined)).toEqual([...ATTACH_GROUPS]);
    });
});

describe("the frames group", () => {
    it("reports the last minute's frames by cause and the latest one by one", () => {
        const url = "https://app.example/assets/index-abc.js?token=SECRET_QUERY#frag";
        const rec = recordOf(frame({ startTime: 99_000, renderStart: 99_100, styleAndLayoutStart: 99_110, scripts: [{ duration: 90, invokerType: "event-listener", invoker: "DIV#SECRET_ID.onclick", sourceURL: url, sourceFunctionName: "onKey", sourceCharPosition: 12 }] }));
        const old = { ...rec, at: 1 };
        const out = framesGroup(99_500, [old, rec]);
        expect(out.count).toBe(1);
        expect(out.latest[0].slowest_scripts).toEqual([{ duration_ms: 90, invoker_type: "event-listener", function: "onKey", file: "index-abc.js" }]);
        const text = JSON.stringify(out);
        expect(text).not.toContain("SECRET");
        expect(text).not.toContain("https");
    });

    it("says the time a full list covers, so a rate taken from it is not too low", () => {
        const rec = recordOf(frame({ startTime: 1 }));
        const full = Array.from({ length: 600 }, (_, i) => ({ ...rec, at: 50_000 + i * 50, duration: 60 }));
        const out = framesGroup(80_000, full);
        expect(out.count).toBe(600);
        expect(out.window_ms).toBe(30_000);
        expect(framesGroup(80_000, full.slice(0, 10)).window_ms).toBe(60_000);
    });
});

describe("the typing and census groups", () => {
    it("say that nothing is running when the probe or the census is not", () => {
        expect(typingGroup(null)).toEqual({ running: false });
        expect(censusGroup(null)).toEqual({ running: false });
    });

    it("carry the window in progress and the last whole one, as numbers", () => {
        let t = 0;
        const probe = createTypingProbe({
            log: () => {},
            now: () => t,
            nextPaint: (atFrame, afterPaint) => {
                atFrame();
                afterPaint();
            },
        });
        t = 10;
        probe.key("composer", 0);
        const g = typingGroup(probe.peek()) as { running: boolean; current: { surface: string; keys: number; worst_ms: number }[]; previous_window: unknown[] };
        expect(g.running).toBe(true);
        expect(g.current).toHaveLength(1);
        expect(g.current[0]).toMatchObject({ surface: "composer", keys: 1 });
        probe.flush();
        const after = typingGroup(probe.peek()) as { current: unknown[]; previous_window: { keys: number }[] };
        expect(after.current).toHaveLength(0);
        expect(after.previous_window[0].keys).toBe(1);
    });

    it("say how long since the last key, and null before any", () => {
        let t = 0;
        const probe = createTypingProbe({ log: () => {}, now: () => t, nextPaint: (atFrame, afterPaint) => (atFrame(), afterPaint()) });
        t = 500;
        expect(typingGroup(probe.peek())).toMatchObject({ since_last_key_ms: null });
        probe.key("composer", 480);
        t = 2_700;
        expect(typingGroup(probe.peek())).toMatchObject({ since_last_key_ms: 2_200 });
        probe.flush();
        t = 9_000;
        expect(typingGroup(probe.peek())).toMatchObject({ since_last_key_ms: 8_500 });
    });

    it("rank the census rows and mark the ones that run more than once per key and pane", () => {
        const c = createCensus();
        c.key();
        c.key();
        c.count("ws", "message", 9);
        c.count("ro", "div.pane", 1);
        const g = censusGroup(c.peek(1)) as { current: { keys: number; rows: { group: string; name: string; count: number; per_key: number | null; suspect: boolean }[] } };
        expect(g.current.keys).toBe(2);
        expect(g.current.rows[0]).toEqual({ group: "ws", name: "message", count: 9, per_key: 4.5, suspect: true });
        expect(g.current.rows[1].suspect).toBe(false);
        c.flush(1);
        expect(c.peek(1).previous?.rows[0].count).toBe(9);
    });
});

describe("what a snapshot never holds", () => {
    it("has no field outside the allow-list, and none of the text, ids, titles or URLs planted on the page", () => {
        document.body.innerHTML =
            '<div class="pane-box" id="MARKER_ID" title="MARKER_TITLE" data-x="MARKER_ATTR" data-role="pane">MARKER_TEXT<a href="https://example.test/MARKER_URL">l</a></div>';
        const stop = startAttachApi();
        const c = createCensus();
        c.key();
        c.count("ro", labelOf(document.querySelector("[data-role=pane]")), 3);
        c.count("mut", labelOf(document.createTextNode("MARKER_TEXT")), 2);
        const probe = createTypingProbe({ log: () => {}, now: () => 5, nextPaint: (a, b) => (a(), b()) });
        probe.key("terminal", 0);
        const out = {
            ...snapshot(),
            census: censusGroup(c.peek(1)),
            typing: typingGroup(probe.peek()),
            frames: framesGroup(1200, [recordOf(frame({ scripts: [{ duration: 50, invokerType: "user-callback", sourceURL: "https://x.test/a.js?MARKER_URL", sourceFunctionName: "go" }] }))]),
        };
        stop?.();
        const text = JSON.stringify(out);
        expect(text).not.toContain("MARKER");
        const unknown = [...fieldNames(out)].filter((k) => !ALLOWED_FIELDS.has(k));
        expect(unknown).toEqual([]);
    });

    it("is published on the window for the host, and withdrawn when stopped", () => {
        const stop = startAttachApi();
        const api = (window as unknown as { __agentmux_attach?: { snapshot: () => Record<string, unknown> } }).__agentmux_attach;
        expect(api?.snapshot().schema).toBe(1);
        expect(Object.keys(api?.snapshot() ?? {}).sort()).toEqual(["census", "frames", "groups", "ipc", "page", "schema", "taken_at_ms", "typing"]);
        stop?.();
        expect((window as unknown as { __agentmux_attach?: unknown }).__agentmux_attach).toBeUndefined();
    });
});
