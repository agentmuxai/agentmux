// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one-way flow's layout reads (#48824). Its ResizeObserver callback runs on every frame the transcript scrolls or
 * streams, and a row rect read is a forced layout whenever anything changed since the last one, so the reads are a
 * budget: one pass over the mounted rows per observation, and none at all for a user scroll, which moves every row
 * by the same distance. A new read in either path fails here.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { OneWayFlow, onScreenTops, topsShiftedBy, type OneWayHost } from "./one-way-flow";

const ROW_H = 200;
const VIEW_H = 600;

interface Harness {
    flow: OneWayFlow;
    scroller: HTMLElement;
    rows: { el: HTMLElement; h: number }[];
    rectReads: () => number;
    resetReads: () => void;
    fire: () => void;
    top: () => number;
    setTop: (v: number) => void;
    setUser: (v: boolean) => void;
    contentHeight: () => number;
}

let roCallback: (() => void) | null = null;

function harness(rowCount = 8): Harness {
    let top = 0;
    let reads = 0;
    let user = false;
    const rows: { el: HTMLElement; h: number }[] = [];
    const contentHeight = () => rows.reduce((a, r) => a + r.h, 0);
    const max = () => Math.max(0, contentHeight() - VIEW_H);
    const scroller = document.createElement("div");
    document.body.appendChild(scroller);
    Object.defineProperties(scroller, {
        clientHeight: { get: () => VIEW_H },
        clientWidth: { get: () => 800 },
        offsetWidth: { get: () => 800 },
        clientTop: { get: () => 0 },
        scrollHeight: { get: () => Math.max(VIEW_H, contentHeight()) },
        scrollTop: {
            get: () => (top = Math.min(top, max())),
            set: (v: number) => {
                top = Math.max(0, Math.min(v, max()));
            },
        },
    });
    scroller.getBoundingClientRect = () => ({ top: 0, bottom: VIEW_H, height: VIEW_H, width: 800 }) as DOMRect;
    const host: OneWayHost = { following: () => true, userActive: () => user, reducedMotion: () => false, wrote: () => {} };
    const flow = new OneWayFlow(host);
    for (let i = 0; i < rowCount; i++) {
        const el = document.createElement("div");
        el.dataset.nodeId = `n${i}`;
        const row = { el, h: ROW_H };
        el.getBoundingClientRect = () => {
            reads++;
            let docTop = 0;
            for (const r of rows) {
                if (r === row) break;
                docTop += r.h;
            }
            return { top: docTop - top, bottom: docTop - top + row.h, height: row.h, width: 800 } as DOMRect;
        };
        rows.push(row);
        scroller.appendChild(el);
        flow.observeRow(el);
    }
    flow.attach(scroller, []);
    top = max();
    roCallback!();
    return {
        flow,
        scroller,
        rows,
        rectReads: () => reads,
        resetReads: () => (reads = 0),
        fire: () => roCallback!(),
        top: () => top,
        setTop: (v) => (top = v),
        setUser: (v) => (user = v),
        contentHeight,
    };
}

beforeEach(() => {
    roCallback = null;
    vi.stubGlobal(
        "ResizeObserver",
        class {
            constructor(cb: () => void) {
                roCallback = cb;
            }
            observe(): void {}
            unobserve(): void {}
            disconnect(): void {}
        },
    );
    vi.stubGlobal("requestAnimationFrame", () => 1);
    vi.stubGlobal("cancelAnimationFrame", () => {});
});

afterEach(() => {
    vi.unstubAllGlobals();
    document.body.innerHTML = "";
});

describe("OneWayFlow layout reads", () => {
    it("an observation that compensates growth reads each row once", () => {
        const h = harness();
        h.rows[2].h += 80; // growth above the rows on screen
        h.resetReads();
        h.fire();
        expect(h.rectReads()).toBe(h.rows.length);
    });

    it("an observation with nothing to compensate reads each row once", () => {
        const h = harness();
        h.resetReads();
        h.fire();
        expect(h.rectReads()).toBe(h.rows.length);
    });

    it("an observation while the user holds the pane reads each row once", () => {
        const h = harness();
        h.setUser(true);
        h.resetReads();
        h.fire();
        expect(h.rectReads()).toBe(h.rows.length);
    });

    it("a user scroll reads no row", () => {
        const h = harness();
        h.setUser(true);
        h.setTop(h.top() - 300);
        h.resetReads();
        h.flow.userScrolled({ scrollTop: h.top(), scrollHeight: h.contentHeight(), clientHeight: VIEW_H });
        expect(h.rectReads()).toBe(0);
    });

    it("a scroll shifts the record to where a fresh read would put it", () => {
        const h = harness();
        h.setUser(true);
        for (const dy of [-300, -120, 40, -25]) {
            h.setTop(h.top() + dy);
            h.flow.userScrolled({ scrollTop: h.top(), scrollHeight: h.contentHeight(), clientHeight: VIEW_H });
        }
        const record = (h.flow as unknown as { baseline: Map<string, number> }).baseline;
        h.resetReads();
        h.fire(); // reads the rows fresh and compares nothing while the user holds the pane
        const fresh = (h.flow as unknown as { baseline: Map<string, number> }).baseline;
        expect([...record.entries()]).toEqual([...fresh.entries()]);
    });

    it("growth above the view after a scroll is still compensated against the shifted record", () => {
        const h = harness();
        h.setUser(true);
        h.setTop(h.top() - 100);
        h.flow.userScrolled({ scrollTop: h.top(), scrollHeight: h.contentHeight(), clientHeight: VIEW_H });
        h.setUser(false);
        h.setTop(h.top() + 100); // back at the bottom, by the user's own scroll
        h.flow.userScrolled({ scrollTop: h.top(), scrollHeight: h.contentHeight(), clientHeight: VIEW_H });
        const at = h.top();
        h.rows[0].h += 60; // a row far above grows: every row below moves down by 60
        h.fire();
        expect(h.top()).toBe(at + 60);
    });
});

describe("row records", () => {
    const rows = new Map([
        ["a", { top: -50, bottom: 150 }],
        ["b", { top: 150, bottom: 350 }],
        ["c", { top: 700, bottom: 900 }],
    ]);

    it("onScreenTops keeps the rows that overlap the viewport", () => {
        expect([...onScreenTops(rows, 600)]).toEqual([["a", -50], ["b", 150]]);
    });

    it("topsShiftedBy moves every top up by the distance scrolled", () => {
        expect([...topsShiftedBy(rows, 30)]).toEqual([["a", -80], ["b", 120], ["c", 670]]);
    });
});
