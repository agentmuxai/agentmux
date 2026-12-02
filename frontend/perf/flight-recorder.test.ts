// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { buildRecord, createFlightRecorder, MIN_GAP_MS, SETTLE_MS, sideOf, STALL_MS, WINDOW_MS, type FlightEntry } from "./flight-recorder";
import type { LongFrame } from "./long-frames";

function harness() {
    let t = 100_000;
    const lines: string[] = [];
    const timers: { at: number; fn: () => void; live: boolean }[] = [];
    const r = createFlightRecorder({
        log: (l) => lines.push(l),
        now: () => t,
        later: (fn, ms) => {
            const timer = { at: t + ms, fn, live: true };
            timers.push(timer);
            return timer;
        },
        cancel: (h) => void ((h as { live: boolean }).live = false),
    });
    const advance = (ms: number): void => {
        t += ms;
        for (const timer of timers) {
            if (timer.live && timer.at <= t) {
                timer.live = false;
                timer.fn();
            }
        }
    };
    return { r, lines, advance, now: () => t };
}

const frame = (startTime: number, duration: number, extra: Partial<LongFrame> = {}): LongFrame => ({ startTime, duration, ...extra });
const json = (line: string) => JSON.parse(line.slice(line.indexOf("{")));

describe("flight recorder", () => {
    it("writes nothing while nothing is slow, however many keys and frames it sees", () => {
        const { r, lines, advance } = harness();
        for (let i = 0; i < 500; i++) {
            r.key("composer", 12);
            r.frame(frame(100_000 + i, 60));
            r.task(55, 100_000 + i);
        }
        advance(60_000);
        expect(lines).toEqual([]);
    });

    it("a record says how much of a frame was neither script nor rendering, and whose a long task was", () => {
        const { r, lines, advance, now } = harness();
        // 6 ms of timer script, then the thread held until rendering begins at 65 of 70 ms.
        r.frame(frame(now() - 300, 70, { blockingDuration: 16, renderStart: now() - 300 + 65, scripts: [{ startTime: now() - 300, duration: 6, invoker: "TimerHandler:setInterval" }] }));
        r.task(64, now() - 294, "self");
        r.task(60, now() - 200);
        r.key("composer", STALL_MS + 10);
        advance(SETTLE_MS + 1);
        expect(lines).toHaveLength(1);
        const rec = json(lines[0]);
        const held = rec.entries.find((e: FlightEntry) => e.k === "frame");
        expect(held).toMatchObject({ ms: 70, cause: "other-task", render: 5, other: 59 });
        const tasks = rec.entries.filter((e: FlightEntry) => e.k === "task");
        expect(tasks).toEqual([expect.objectContaining({ ms: 64, who: "self" }), expect.not.objectContaining({ who: expect.anything() })]);
    });

    it("a key at the stall mark writes one record, after the settle wait, with the frames around it", () => {
        const { r, lines, advance, now } = harness();
        r.frame(frame(now() - 400, 240, { scripts: [{ duration: 290, invokerType: "event-listener", invoker: "message", sourceURL: "https://x/assets/app.js", sourceFunctionName: "flush" }] }));
        r.key("composer", STALL_MS + 10);
        advance(SETTLE_MS - 1);
        expect(lines).toHaveLength(0);
        r.frame(frame(now() + 10, 80));
        advance(2);
        expect(lines).toHaveLength(1);
        const rec = json(lines[0]);
        expect(lines[0].startsWith("[perf] stall-record ")).toBe(true);
        expect(rec.reason).toBe("key-to-paint");
        expect(rec.keys.worst).toBe(STALL_MS + 10);
        const kinds = rec.entries.map((e: FlightEntry) => e.k);
        expect(kinds).toContain("frame");
        expect(rec.entries.find((e: FlightEntry) => e.k === "frame" && e.ms === 240).scripts[0]).toContain("flush");
    });

    it("a janky stretch is one record in the gap, and the next stall after the gap is another", () => {
        const { r, lines, advance } = harness();
        for (let i = 0; i < 20; i++) {
            r.key("composer", 400);
            advance(500);
        }
        expect(lines).toHaveLength(1);
        advance(MIN_GAP_MS);
        r.key("composer", 400);
        advance(SETTLE_MS + 1);
        expect(lines).toHaveLength(2);
    });

    it("an explicit dump writes at once whatever the gap, and says its reason", () => {
        const { r, lines } = harness();
        r.key("composer", 20);
        r.dump("command");
        r.dump("command");
        expect(lines).toHaveLength(2);
        expect(json(lines[0]).reason).toBe("command");
    });

    it("holds only the last window: older entries and counts are gone from the record", () => {
        const { r, lines, advance } = harness();
        r.count("ws-message", 5);
        r.ipc("old_call", 40);
        advance(WINDOW_MS + 2000);
        r.count("ws-message", 2);
        r.dump("command");
        const rec = json(lines[0]);
        expect(rec.counts["ws-message"]).toEqual({ total: 2, peak: 2 });
        expect(rec.entries.some((e: FlightEntry) => e.k === "ipc")).toBe(false);
    });

    it("counts events per second: a total and the busiest second", () => {
        const { r, lines, advance } = harness();
        for (let i = 0; i < 3; i++) r.count("ws-message");
        advance(1000);
        r.count("ws-message", 7);
        r.dump("command");
        expect(json(lines[0]).counts["ws-message"]).toEqual({ total: 10, peak: 7 });
    });

    it("keeps only the slow keys in the record's entries but summarises all of them", () => {
        const { r, lines } = harness();
        for (let i = 0; i < 100; i++) r.key("composer", 10);
        r.key("composer", 120);
        r.dump("command");
        const rec = json(lines[0]);
        expect(rec.keys.n).toBe(101);
        expect(rec.entries.filter((e: FlightEntry) => e.k === "key")).toHaveLength(1);
    });

    it("a record stays under the line cap and is always valid JSON", () => {
        const entries: FlightEntry[] = Array.from({ length: 1000 }, (_, i) => ({ t: i, k: "frame", ms: 300 + i, cause: "script", scripts: ["x".repeat(180), "y".repeat(180), "z".repeat(180)] }));
        const line = buildRecord(entries, new Map(), 2000, "long-frame");
        expect(line).not.toBeNull();
        expect(line!.length).toBeLessThan(8000);
        expect(() => json(line!)).not.toThrow();
        expect(json(line!).droppedEntries).toBeGreaterThan(0);
    });

    it("holds no text: the record carries names and numbers only", () => {
        const { r, lines } = harness();
        r.ipc("pane_rect_update", 40);
        r.key("composer", 300);
        r.dump("command");
        const rec = json(lines[0]);
        expect(Object.keys(rec).sort()).toEqual(["counts", "entries", "keys", "reason", "side", "windowS"]);
        for (const e of rec.entries as FlightEntry[]) expect(["frame", "task", "key", "ipc"]).toContain(e.k);
    });

    it("stop cancels a pending record", () => {
        const { r, lines, advance } = harness();
        r.key("composer", 500);
        r.stop();
        advance(SETTLE_MS + 5);
        expect(lines).toEqual([]);
    });

    it("an empty recorder has no record to write", () => {
        const { r, lines } = harness();
        r.dump("command");
        expect(lines).toEqual([]);
    });

    it("a key costs far under the 0.2 ms a key the always-on part may spend", () => {
        const r = createFlightRecorder({ log: () => {} });
        const started = performance.now();
        for (let i = 0; i < 20_000; i++) {
            r.key("composer", 10);
            r.count("ws-message");
        }
        const perKey = (performance.now() - started) / 20_000;
        expect(perKey).toBeLessThan(0.02);
    });

    it("counting alone, with nothing else happening, holds only the last window of seconds", () => {
        const { r, advance } = harness();
        for (let i = 0; i < 300; i++) {
            r.count("ws-message");
            advance(1000);
        }
        expect(r.held().seconds).toBeLessThanOrEqual(WINDOW_MS / 1000 + 1);
    });

    describe("the host's side of a stall", () => {
        it("keeps where a slow IPC call spent its time, and only numbers", () => {
            const { r, lines } = harness();
            r.ipc("browser_panes_set_rects", 240, { to: 20, host: 150, back: 70 });
            r.ipc("input_select", 40, { host: 30 });
            r.dump("command");
            const ipc = json(lines[0]).entries.filter((e: FlightEntry) => e.k === "ipc");
            expect(ipc).toMatchObject([
                { command: "browser_panes_set_rects", ms: 240, to: 20, host: 150, back: 70 },
                { command: "input_select", ms: 40, host: 30 },
            ]);
            expect(ipc[1].to).toBeUndefined();
        });

        it("reports the host's load over the window, and none when the page had no reading", () => {
            const { r, lines, advance } = harness();
            r.key("composer", 300);
            r.dump("command");
            expect(json(lines[0]).host).toBeUndefined();
            for (const cpu of [20, 40, 96]) {
                r.host(cpu);
                advance(1000);
            }
            r.dump("command");
            expect(json(lines.at(-1)!).host).toEqual({ n: 3, avg: 52, peak: 96 });
        });

        it("adds this server's and the desktop host's own peak CPU when the host reports them", () => {
            const { r, lines, advance } = harness();
            r.host(30, { srv: 12, cef: 4 });
            advance(1000);
            r.host(40, { srv: 55.4, cef: 9 });
            advance(1000);
            r.host(50);
            r.key("composer", 300);
            r.dump("command");
            expect(json(lines.at(-1)!).host).toEqual({ n: 3, avg: 40, peak: 50, srvPeak: 55, cefPeak: 9 });
        });

        it("tells a stall on a waiting IPC call, a busy host and the page apart", () => {
            const slow: FlightEntry = { t: 1, k: "ipc", ms: 400, command: "x", to: 10, host: 350, back: 40 };
            const quiet: FlightEntry = { t: 1, k: "ipc", ms: 30, command: "x", host: 20 };
            expect(sideOf([slow], [])).toBe("ipc-wait");
            expect(sideOf([quiet], [{ t: 1, cpu: 95 }])).toBe("host-busy");
            expect(sideOf([quiet], [{ t: 1, cpu: 40 }])).toBe("page");
            expect(sideOf([], [])).toBe("page");
        });

        it("drops host readings that left the window", () => {
            const { r, lines, advance } = harness();
            r.host(99);
            advance(WINDOW_MS + 1000);
            r.host(10);
            r.key("composer", 300);
            r.dump("command");
            expect(json(lines[0]).host).toEqual({ n: 1, avg: 10, peak: 10 });
        });
    });
});
