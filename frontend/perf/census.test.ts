// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import { census, createCensus, formatCensus, IDLE_MUTATIONS_MIN, labelOf, MUTATION_SAMPLE_MS, SLOW_RO_LINES, SLOW_RO_MS, slowResizeLine, startCensus, TOP } from "./census";

afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = "";
});

describe("labelOf", () => {
    it("names an element by tag and first class, never its id, text or attributes", () => {
        const el = document.createElement("div");
        el.id = "secret-id";
        el.className = "agent-document-row is-open";
        el.setAttribute("data-path", "C:/private/file.ts");
        el.textContent = "hello";
        expect(labelOf(el)).toBe("div.agent-document-row");
        expect(labelOf(document.createElement("span"))).toBe("span");
        expect(labelOf(el.firstChild)).toBe("#text in div.agent-document-row");
        expect(labelOf(document)).toBe("#document");
        expect(labelOf(null)).toBe("?");
    });
});

describe("the census line", () => {
    const rows = (n: number) => Array.from({ length: n }, (_, i) => ({ group: "ro", name: `div.c${i}`, n: i + 1 }));

    it("lists the top rows by count with a count per key", () => {
        const line = formatCensus(rows(14), 100, 100, 10, false);
        const listed = line.split(": ")[1].split(" | ");
        expect(listed).toHaveLength(TOP);
        expect(listed[0]).toBe("ro div.c13 14 (0.14/key)");
        expect(line).toContain("keys=100 panes=10");
    });

    it("marks a row that ran more than once per key for each pane open, and not one that did not", () => {
        const many = [{ group: "ro", name: "div.a", n: 2500 }, { group: "ro", name: "div.b", n: 900 }];
        const line = formatCensus(many, 100, 100, 10, false);
        expect(line).toContain("SUSPECT ro div.a 2500 (25.00/key)");
        expect(line).not.toContain("SUSPECT ro div.b");
        // The same count with one pane open is a suspect.
        expect(formatCensus(many, 100, 100, 1, false)).toContain("SUSPECT ro div.b");
    });

    it("divides the sampled DOM changes by the keys typed in the sample, and says so", () => {
        const line = formatCensus([{ group: "mut", name: "childList div.x", n: 50 }], 600, 25, 1, true);
        expect(line).toContain("mut childList div.x 50 (2.00/key)");
        expect(line).toContain(`mut-sample=${MUTATION_SAMPLE_MS / 1000}s keys-in-sample=25`);
    });
});

describe("createCensus", () => {
    it("writes nothing for a window with no keys, and starts a new window after each flush", () => {
        const c = createCensus();
        c.count("ws", "message", 5);
        expect(c.flush(1)).toBeNull();
        c.key();
        c.count("ws", "message", 3);
        expect(c.flush(1)).toContain("ws message 3 (3.00/key)");
        c.key();
        expect(c.flush(1)).toContain("nothing counted");
    });

    it("makes a line for a busy minute with no keys, and none for a quiet one", () => {
        const c = createCensus();
        c.count("mut", "childList div.a", IDLE_MUTATIONS_MIN - 1);
        expect(c.flush(3)).toBeNull();
        c.count("mut", "childList div.a", IDLE_MUTATIONS_MIN);
        const line = c.flush(3)!;
        expect(line).toContain("keys=0 panes=3");
        expect(line).toContain(`mut childList div.a ${IDLE_MUTATIONS_MIN} (-/key)`);
        expect(line).not.toContain("SUSPECT");
        // The count starts over each window: the busy minute does not carry into the next.
        c.count("mut", "childList div.a", 10);
        expect(c.flush(3)).toBeNull();
    });

    it("bounds the names it holds, and counts the rest together", () => {
        const c = createCensus();
        c.key();
        for (let i = 0; i < 700; i++) c.count("ro", `div.n${i}`);
        const line = c.flush(1)!;
        expect(line).toContain("ro other");
    });

    it("counts keys in the sample separately", () => {
        const c = createCensus();
        c.key();
        c.sampling(true);
        c.key();
        c.key();
        c.count("mut", "attributes div.a", 4);
        c.sampling(false);
        c.key();
        expect(c.flush(1)).toContain("mut attributes div.a 4 (2.00/key)");
    });
});

describe("on the page", () => {
    it("counts resize reports by target class and still calls the callback with the entries", () => {
        const reports: ResizeObserverCallback[] = [];
        class Fake {
            constructor(cb: ResizeObserverCallback) {
                reports.push(cb);
            }
            observe() {}
            unobserve() {}
            disconnect() {}
        }
        const original = window.ResizeObserver;
        window.ResizeObserver = Fake as unknown as typeof ResizeObserver;
        const stop = startCensus()!;
        const seen: number[] = [];
        new window.ResizeObserver((entries) => seen.push(entries.length));
        const target = document.createElement("div");
        target.className = "agent-document-row";
        reports[0]([{ target } as unknown as ResizeObserverEntry, { target } as unknown as ResizeObserverEntry], {} as ResizeObserver);
        census()!.key();
        stop();
        expect(seen).toEqual([2]);
        expect(window.ResizeObserver).toBe(Fake);
        window.ResizeObserver = original;
        expect(census()).toBeNull();
    });

    it("writes one census line a minute when keys were typed, and none when not", () => {
        vi.useFakeTimers();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const stop = startCensus()!;
        vi.advanceTimersByTime(60_000);
        expect(warn).not.toHaveBeenCalled();
        census()!.key();
        census()!.count("ws", "message");
        vi.advanceTimersByTime(60_000);
        expect(warn).toHaveBeenCalledTimes(1);
        expect(String(warn.mock.calls[0][0])).toMatch(/^\[perf\] census window=60s keys=1 panes=0.*ws message 1/);
        stop();
        warn.mockRestore();
    });
});

describe("a slow resize callback", () => {
    const entry = (cls: string) => {
        const target = document.createElement("div");
        target.className = cls;
        target.id = "private-id";
        target.textContent = "private text";
        return { target } as unknown as ResizeObserverEntry;
    };

    it("is named by the kinds of element it was handling, most first, and never by an id or text", () => {
        const line = slowResizeLine(708.4, [entry("agent-document-row"), entry("pane-tab"), entry("agent-document-row"), entry("a"), entry("b")]);
        expect(line).toBe("[perf] ro-slow ms=708 reports=5 for div.agent-document-row x2, div.pane-tab, div.a");
        expect(line).not.toMatch(/private/);
    });

    it("makes a line when a callback runs for SLOW_RO_MS or more, at most SLOW_RO_LINES in a minute, and a quick one makes none", () => {
        const reports: ResizeObserverCallback[] = [];
        class Fake {
            constructor(cb: ResizeObserverCallback) {
                reports.push(cb);
            }
            observe() {}
            unobserve() {}
            disconnect() {}
        }
        const original = window.ResizeObserver;
        window.ResizeObserver = Fake as unknown as typeof ResizeObserver;
        let now = 1_000;
        const clock = vi.spyOn(performance, "now").mockImplementation(() => now);
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const stop = startCensus()!;
        let took = 5;
        new window.ResizeObserver(() => {
            now += took;
        });
        const run = () => reports[0]([entry("agent-document-row")], {} as ResizeObserver);
        run();
        expect(warn).not.toHaveBeenCalled();
        took = SLOW_RO_MS;
        for (let i = 0; i < SLOW_RO_LINES + 3; i++) run();
        expect(warn).toHaveBeenCalledTimes(SLOW_RO_LINES);
        expect(String(warn.mock.calls[0][0])).toBe(`[perf] ro-slow ms=${SLOW_RO_MS} reports=1 for div.agent-document-row`);
        now += 60_000;
        run();
        expect(warn).toHaveBeenCalledTimes(SLOW_RO_LINES + 1);
        stop();
        warn.mockRestore();
        clock.mockRestore();
        window.ResizeObserver = original;
    });
});
