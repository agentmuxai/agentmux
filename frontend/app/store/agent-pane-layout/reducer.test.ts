// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import {
    effectiveHeight,
    positions,
    totalSize,
    update,
    windowRange,
    windowRangeOf,
} from "./reducer";
import {
    AgentPaneLayoutCommand,
    AgentPaneLayoutState,
    DEFAULT_ROW_PX,
    ROW_GAP_PX,
    initialState,
} from "./types";

const apply = (
    s: AgentPaneLayoutState,
    cmd: AgentPaneLayoutCommand,
): AgentPaneLayoutState => update(s, cmd).state;

/** Tiny deterministic LCG so property-test failures reproduce. */
function rng(seed: number): () => number {
    let x = seed >>> 0;
    return () => {
        // numerical recipes LCG
        x = (1664525 * x + 1013904223) >>> 0;
        return x / 0x100000000;
    };
}

describe("agent-pane-layout reducer", () => {
    describe("INV-1 — positions are a non-overlapping prefix-sum, ROW_GAP_PX apart", () => {
        const assertPrefixSum = (s: AgentPaneLayoutState): void => {
            const pos = positions(s);
            expect(pos.length).toBe(s.orderedIds.length);
            let cursor = s.scrollMarginPx;
            for (let i = 0; i < pos.length; i++) {
                const p = pos[i];
                // finite, non-negative heights (guarded ingest)
                expect(Number.isFinite(p.height)).toBe(true);
                expect(p.height).toBeGreaterThanOrEqual(0);
                // slot is self-consistent
                expect(p.start).toBe(cursor);
                expect(p.end).toBe(p.start + p.height);
                // exactly one gap after the previous row → no overlap, and the
                // same spacing the streaming buffer's flex gap gives its rows
                if (i > 0) expect(p.start).toBe(pos[i - 1].end + ROW_GAP_PX);
                cursor = p.end + ROW_GAP_PX;
            }
            // totalSize is every row plus the gap after it (independent of
            // margin) — the trailing gap separates the last head row from the
            // streaming buffer's first row the way buffer rows are separated.
            expect(totalSize(s)).toBe(cursor - s.scrollMarginPx);
        };

        it("ROW_GAP_PX agrees with the CSS on both sides of the head/buffer seam, so a row keeps its position when it migrates", () => {
            const scss = readFileSync(
                join(dirname(fileURLToPath(import.meta.url)), "../../view/agent/styles/_document.scss"),
                "utf8",
            );
            const rule = (selector: string): string => {
                const m = new RegExp(`${selector.replace(/[.]/g, "\\.")}\\s*\\{([^}]*)\\}`).exec(scss);
                expect(m, `no rule for ${selector}`).not.toBeNull();
                return m![1];
            };
            const px = (block: string, prop: string): number | undefined => {
                const v = new RegExp(`(?:^|\\s)${prop}:\\s*(-?\\d+(?:\\.\\d+)?)px`).exec(block)?.[1];
                return v === undefined ? undefined : Number(v);
            };
            // Rows inside the buffer are spaced by its flex gap.
            expect(px(rule(".agent-document-streaming-buffer"), "gap")).toBe(ROW_GAP_PX);
            // The head and the buffer are siblings in .agent-document's flex
            // column; its gap would ADD a second gap at the seam (totalSize
            // already ends with one) unless the virtualizer cancels it.
            const containerGap = px(rule(".agent-document "), "gap") ?? 0;
            expect(px(rule(".agent-document-virtualizer"), "margin-bottom") ?? 0).toBe(-containerGap);
        });

        it("the head/buffer seam is exactly one ROW_GAP_PX: a migrating row lands where it was", () => {
            // Buffer row b0 sits right after the head: at scrollMargin +
            // totalSize (+ container gap − the virtualizer's cancelling margin,
            // which sum to 0). After it migrates it is the head's next row.
            let s = initialState();
            s = apply(s, { type: "ScrollMarginChanged", px: 10 });
            for (const heads of [[], ["h0"], ["h0", "h1"]]) {
                let before = apply(s, { type: "NodesChanged", orderedIds: heads });
                for (const id of heads) before = apply(before, { type: "RowMeasured", nodeId: id, state: "collapsed", cssPx: 30 });
                const b0At = before.scrollMarginPx + totalSize(before);
                let after = apply(before, { type: "NodesChanged", orderedIds: [...heads, "b0"] });
                after = apply(after, { type: "RowMeasured", nodeId: "b0", state: "collapsed", cssPx: 55 });
                const pos = positions(after);
                expect(pos[pos.length - 1].start, `head of ${heads.length}`).toBe(b0At);
                // …and the next buffer row (b1) is still where it was: b0At + 55 + gap.
                expect(after.scrollMarginPx + totalSize(after), `head of ${heads.length}`).toBe(b0At + 55 + ROW_GAP_PX);
            }
        });

        it("holds for a hand-built mixed state", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a", "b", "c", "d"] });
            s = apply(s, { type: "ScrollMarginChanged", px: 12 });
            s = apply(s, { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: 23 });
            s = apply(s, { type: "EstimateSet", nodeId: "b", state: "collapsed", cssPx: 40 });
            s = apply(s, { type: "ExpansionResolved", nodeId: "c", to: { open: true, via: "pin" } });
            s = apply(s, { type: "RowMeasured", nodeId: "c", state: "expanded", cssPx: 180 });
            // d: no measurement, no estimate → DEFAULT_ROW_PX
            assertPrefixSum(s);
            const pos = positions(s);
            expect(pos.map((p) => p.height)).toEqual([23, 40, 180, DEFAULT_ROW_PX]);
            expect(pos[0].start).toBe(12); // scrollMargin
        });

        it("holds across ANY random command sequence (property test)", () => {
            const ids = ["n0", "n1", "n2", "n3", "n4", "n5"];
            for (let seed = 1; seed <= 40; seed++) {
                const rand = rng(seed);
                const pick = <T>(arr: T[]): T => arr[Math.floor(rand() * arr.length)];
                let s = initialState();
                let measuresApplied = 0;
                s = apply(s, { type: "NodesChanged", orderedIds: ids });

                for (let step = 0; step < 120; step++) {
                    const k = Math.floor(rand() * 11);
                    const id = pick(ids);
                    const st = rand() < 0.5 ? "collapsed" : "expanded";
                    let cmd: AgentPaneLayoutCommand;
                    switch (k) {
                        case 0:
                            cmd = { type: "RowMeasured", nodeId: id, state: st, cssPx: Math.floor(rand() * 400) };
                            break;
                        case 1:
                            cmd = { type: "EstimateSet", nodeId: id, state: st, cssPx: Math.floor(rand() * 400) };
                            break;
                        case 2:
                            cmd = { type: "ExpansionResolved", nodeId: id, to: { open: true, via: "pin" } };
                            break;
                        case 3:
                            cmd = { type: "ExpansionResolved", nodeId: id, to: { open: false } };
                            break;
                        case 4:
                            cmd = { type: "ExpansionResolved", nodeId: id, to: { open: true, via: "auto" } };
                            break;
                        case 5:
                            cmd = { type: "ExpansionResolved", nodeId: id, to: { open: true, via: "default" } };
                            break;
                        case 6:
                            cmd = { type: "MeasurementInvalidated", nodeId: id };
                            break;
                        case 7:
                            cmd = { type: "Scrolled", scrollTop: Math.floor(rand() * 2000), viewportPx: Math.floor(rand() * 800) };
                            break;
                        case 8:
                            cmd = { type: "ScrollMarginChanged", px: Math.floor(rand() * 60) };
                            break;
                        case 9:
                            cmd = { type: "ZoomChanged", zoom: 0.5 + rand() * 1.5 };
                            break;
                        default: {
                            // occasionally mutate the id set (prepend/truncate)
                            const cut = Math.floor(rand() * ids.length);
                            cmd = { type: "NodesChanged", orderedIds: ids.slice(cut) };
                        }
                    }
                    const before = s;
                    s = apply(s, cmd);
                    // anti-vacuity counts measurements that ACTUALLY wrote to
                    // state — not ones dropped (unknown id / no-op / invalid px).
                    if (
                        (cmd.type === "RowMeasured" || cmd.type === "EstimateSet") &&
                        s !== before
                    ) {
                        measuresApplied++;
                    }
                    assertPrefixSum(s);
                    // window range is always a valid (possibly empty) slice
                    const w = windowRange(s);
                    expect(w.startIndex).toBeGreaterThanOrEqual(0);
                    expect(w.endIndex).toBeLessThan(s.orderedIds.length);
                }
                // anti-vacuity: the sequence actually exercised measurement
                expect(measuresApplied).toBeGreaterThan(0);
            }
        });

        it("rejects non-finite / non-positive measurements incl. 0 (keeps the sum clean)", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a"] });
            // 0 is rejected on purpose — a real row is never 0 tall, so a 0 read
            // is a transient mount/expansion glitch (the stale-0 class). codex P1.
            for (const bad of [NaN, Infinity, -Infinity, -5, 0]) {
                const rm = update(s, { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: bad });
                expect(rm.state).toBe(s); // dropped, same ref
                expect(rm.events[0]).toMatchObject({ type: "command-dropped", reason: "invalid-measure-px" });
                // EstimateSet shares the same isValidPx guard.
                const es = update(s, { type: "EstimateSet", nodeId: "a", state: "collapsed", cssPx: bad });
                expect(es.state).toBe(s);
                expect(es.events[0]).toMatchObject({ type: "command-dropped", reason: "invalid-estimate-px" });
            }
            expect(effectiveHeight(s, "a")).toBe(DEFAULT_ROW_PX);
        });
    });

    describe("INV-2 — zoom is layout-invariant", () => {
        it("ZoomChanged does not alter positions / heights / estimates", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a", "b"] });
            s = apply(s, { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: 30 });
            s = apply(s, { type: "RowMeasured", nodeId: "b", state: "collapsed", cssPx: 50 });
            const before = positions(s);
            const heightsRef = s.heights;
            const estimatesRef = s.estimates;
            const idsRef = s.orderedIds;

            const r = update(s, { type: "ZoomChanged", zoom: 0.5 });
            expect(r.events[0]).toMatchObject({ type: "zoom-changed-no-relayout", zoom: 0.5 });
            // layout inputs untouched (same references)
            expect(r.state.heights).toBe(heightsRef);
            expect(r.state.estimates).toBe(estimatesRef);
            expect(r.state.orderedIds).toBe(idsRef);
            // positions identical
            expect(positions(r.state)).toEqual(before);
        });

        it("ZoomChanged to the same value is a no-op (same ref)", () => {
            const s = initialState();
            expect(update(s, { type: "ZoomChanged", zoom: 1 }).state).toBe(s);
        });
    });

    describe("INV-3 — measurements are keyed by expansion state", () => {
        it("an expanded measurement never contaminates the collapsed slot", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["x"] });
            s = apply(s, { type: "RowMeasured", nodeId: "x", state: "collapsed", cssPx: 24 });
            expect(effectiveHeight(s, "x")).toBe(24); // collapsed by default

            s = apply(s, { type: "ExpansionResolved", nodeId: "x", to: { open: true, via: "pin" } });
            // expanded slot unmeasured → falls back to default
            expect(effectiveHeight(s, "x")).toBe(DEFAULT_ROW_PX);

            s = apply(s, { type: "RowMeasured", nodeId: "x", state: "expanded", cssPx: 200 });
            expect(effectiveHeight(s, "x")).toBe(200);

            // collapse again → original collapsed measurement intact
            s = apply(s, { type: "ExpansionResolved", nodeId: "x", to: { open: false } });
            expect(effectiveHeight(s, "x")).toBe(24);
        });

        it("effectiveHeight precedence: measured > estimate > default", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["x"] });
            expect(effectiveHeight(s, "x")).toBe(DEFAULT_ROW_PX);
            s = apply(s, { type: "EstimateSet", nodeId: "x", state: "collapsed", cssPx: 60 });
            expect(effectiveHeight(s, "x")).toBe(60);
            s = apply(s, { type: "RowMeasured", nodeId: "x", state: "collapsed", cssPx: 47 });
            expect(effectiveHeight(s, "x")).toBe(47);
        });
    });

    describe("expansion semantics", () => {
        // expansion commands are guarded by idSet, so the row must be present.
        const withRow = () => apply(initialState(), { type: "NodesChanged", orderedIds: ["t"] });

        it("ExpansionResolved sets the exact value (incl. via:default)", () => {
            let s = withRow();
            s = apply(s, { type: "ExpansionResolved", nodeId: "t", to: { open: true, via: "default" } });
            expect(s.expansion.get("t")).toEqual({ open: true, via: "default" });
            // resolving back to collapsed clears the key
            s = apply(s, { type: "ExpansionResolved", nodeId: "t", to: { open: false } });
            expect(s.expansion.has("t")).toBe(false);
        });

        it("ExpansionResolved drops for an unknown id", () => {
            const s = withRow();
            const r = update(s, { type: "ExpansionResolved", nodeId: "ghost", to: { open: true, via: "default" } });
            expect(r.state).toBe(s);
            expect(r.events[0]).toMatchObject({ type: "command-dropped", reason: "expansion-unknown-id" });
        });
    });

    describe("NodesChanged — pruning by set membership", () => {
        it("prunes heights/estimates/expansion for removed ids, keeps survivors", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a", "b", "c"] });
            s = apply(s, { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: 10 });
            s = apply(s, { type: "RowMeasured", nodeId: "b", state: "collapsed", cssPx: 20 });
            s = apply(s, { type: "ExpansionResolved", nodeId: "b", to: { open: true, via: "pin" } });
            s = apply(s, { type: "EstimateSet", nodeId: "c", state: "collapsed", cssPx: 30 });

            const r = update(s, { type: "NodesChanged", orderedIds: ["a", "c"] });
            expect(r.events).toContainEqual({ type: "ids-pruned", removed: 1 });
            // b gone from every map
            expect(r.state.heights.has("b")).toBe(false);
            expect(r.state.expansion.has("b")).toBe(false);
            // survivors keep their measurements
            expect(effectiveHeight(r.state, "a")).toBe(10);
            expect(effectiveHeight(r.state, "c")).toBe(30);
        });

        it("identical id list is a no-op (same ref)", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a", "b"] });
            expect(update(s, { type: "NodesChanged", orderedIds: ["a", "b"] }).state).toBe(s);
        });

        it("snapshots the orderedIds payload — caller mutation can't desync state (codex P2)", () => {
            const mutable = ["a", "b"];
            const s = apply(initialState(), { type: "NodesChanged", orderedIds: mutable });
            mutable.pop(); // caller mutates the array AFTER dispatch
            expect(s.orderedIds).toEqual(["a", "b"]); // state unaffected
            expect([...s.idSet].sort()).toEqual(["a", "b"]); // idSet still in lockstep
        });

        it("drops a late measurement for a removed id (no stale re-entry)", () => {
            // reagent P2 on #1236: a ResizeObserver firing AFTER NodesChanged
            // removed the row must not write its height back — else re-adding the
            // id later preserves the obsolete measurement past the prune.
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a", "b"] });
            s = apply(s, { type: "RowMeasured", nodeId: "b", state: "collapsed", cssPx: 90 });
            s = apply(s, { type: "NodesChanged", orderedIds: ["a"] }); // b removed
            const late = update(s, { type: "RowMeasured", nodeId: "b", state: "collapsed", cssPx: 90 });
            expect(late.state).toBe(s); // dropped, same ref
            expect(late.events[0]).toMatchObject({ type: "command-dropped", reason: "measure-unknown-id" });
            // re-add b → it comes back clean (no stale 90), falling to default
            const readded = apply(s, { type: "NodesChanged", orderedIds: ["a", "b"] });
            expect(effectiveHeight(readded, "b")).toBe(DEFAULT_ROW_PX);
        });

        it("drops a late EstimateSet for a removed id (same guard as RowMeasured)", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a", "b"] });
            s = apply(s, { type: "NodesChanged", orderedIds: ["a"] }); // b removed
            const r = update(s, { type: "EstimateSet", nodeId: "b", state: "collapsed", cssPx: 50 });
            expect(r.state).toBe(s); // dropped, same ref
            expect(r.events[0]).toMatchObject({ type: "command-dropped", reason: "estimate-unknown-id" });
        });

        it("a measured row that scrolls out (stays in orderedIds) keeps its height", () => {
            // models the stuck-estimate-after-recycle bug being structurally fixed:
            // scroll-out doesn't change orderedIds, so heights survive.
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a", "b", "c"] });
            s = apply(s, { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: 18 });
            s = apply(s, { type: "Scrolled", scrollTop: 5000, viewportPx: 400 }); // a is far off-screen
            expect(effectiveHeight(s, "a")).toBe(18); // not reset to estimate/default
        });
    });

    describe("MeasurementInvalidated — content growth forces a clean re-measure", () => {
        it("clears the whole RowHeight for the node", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a"] });
            s = apply(s, { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: 24 });
            s = apply(s, { type: "RowMeasured", nodeId: "a", state: "expanded", cssPx: 200 });
            const r = update(s, { type: "MeasurementInvalidated", nodeId: "a" });
            expect(r.state.heights.has("a")).toBe(false);
            expect(r.events[0]).toMatchObject({ type: "measurement-invalidated", nodeId: "a" });
            // invalidating an unmeasured node is a no-op (same ref)
            expect(update(r.state, { type: "MeasurementInvalidated", nodeId: "a" }).state).toBe(r.state);
        });
    });

    describe("windowRange — binary search over the prefix sum", () => {
        const build = (): AgentPaneLayoutState => {
            let s = initialState();
            const ids = Array.from({ length: 20 }, (_, i) => `r${i}`);
            s = apply(s, { type: "NodesChanged", orderedIds: ids });
            // each row 100px tall (collapsed)
            for (const id of ids) {
                s = apply(s, { type: "RowMeasured", nodeId: id, state: "collapsed", cssPx: 100 });
            }
            return apply(s, { type: "ScrollMarginChanged", px: 0 });
        };

        it("returns the rows overlapping the viewport, padded by overscan", () => {
            let s = { ...build(), overscan: 5, overscanPx: 0 }; // 20 rows × 100px = 2000px; five rows of overscan, no pixel overscan
            s = apply(s, { type: "Scrolled", scrollTop: 1000, viewportPx: 300 });
            const w = windowRange(s);
            // Rows are 100px + ROW_GAP_PX apart: row 9 spans 936..1036 and
            // row 12 starts at 1248, so rows 9..12 overlap [1000, 1300);
            // ±5 overscan, clamped.
            expect(w.startIndex).toBe(4);
            expect(w.endIndex).toBe(17);
        });

        it("covers at least overscanPx past each edge when the rows are thin", () => {
            // 40 rows of 20px (24px apart): the default three rows of overscan is only 72px.
            let s = initialState();
            const ids = Array.from({ length: 40 }, (_, i) => `t${i}`);
            s = apply(s, { type: "NodesChanged", orderedIds: ids });
            for (const id of ids) s = apply(s, { type: "RowMeasured", nodeId: id, state: "collapsed", cssPx: 20 });
            s = apply(s, { type: "Scrolled", scrollTop: 480, viewportPx: 200 });
            const withRows = windowRangeOf(positions({ ...s, overscanPx: 0 }), 480, 200, s.overscan);
            const withPx = windowRange({ ...s, overscanPx: 300 });
            expect(withPx.startIndex).toBeLessThan(withRows.startIndex);
            expect(withPx.endIndex).toBeGreaterThan(withRows.endIndex);
            // Every row within 300px above the viewport top (480) and below its bottom (680) is in the window.
            const pos = positions(s);
            for (const [i, p] of pos.entries()) {
                if (p.end > 480 - 300 && p.start < 680 + 300) {
                    expect(i).toBeGreaterThanOrEqual(withPx.startIndex);
                    expect(i).toBeLessThanOrEqual(withPx.endIndex);
                }
            }
        });

        it("a viewport that grows under a stale window still lands on rendered rows (the composer emptying on send)", () => {
            // The browser clamps the scroll position down by the growth: the window computed before the clamp
            // must still reach the new viewport top.
            let s = initialState();
            const ids = Array.from({ length: 60 }, (_, i) => `g${i}`);
            s = apply(s, { type: "NodesChanged", orderedIds: ids });
            for (const id of ids) s = apply(s, { type: "RowMeasured", nodeId: id, state: "collapsed", cssPx: 20 });
            const contentEnd = positions(s)[59].end;
            const before = windowRangeOf(positions(s), contentEnd - 800, 800, s.overscan, s.overscanPx);
            const grownTop = contentEnd - 800 - 250; // 250px taller viewport at the bottom (a composer of a few lines): the scroll position clamps down by 250
            const firstVisible = positions(s).findIndex((p) => p.end > grownTop);
            expect(before.startIndex).toBeLessThanOrEqual(firstVisible);
        });

        it("mounts 3 rows or 300 px past the view, no more: what a frame costs follows how much the page carries", () => {
            // Measured on twenty streaming panes (100 keys a second): at 600 px and 5 rows the layer pass took 12.7 and
            // 12.8 ms a frame and the main frame 22 ms; at 300 px and 3 rows, 8.4 and 7.6 ms and 15 ms, with 23% to 29%
            // fewer elements on the page and no blank stretch in a fast scroll. A larger window is a cost in every
            // pane's every frame; change these only with a measurement (docs/specs/REPORT_TYPING_AT_THE_DISPLAY_FLOOR_2026_12_03.md).
            const s = initialState();
            expect(s.overscan).toBe(3);
            expect(s.overscanPx).toBe(300);
        });

        it("empty region → empty range", () => {
            const s = initialState();
            expect(windowRange(s)).toEqual({ startIndex: 0, endIndex: -1 });
        });

        it("scrolled past the end → the last rows, never an empty window over rows that exist", () => {
            let s = build(); // 20 rows
            s = apply(s, { type: "Scrolled", scrollTop: 9000, viewportPx: 300 });
            const w = windowRange(s);
            expect(w.endIndex).toBe(19);
            expect(w.startIndex).toBeLessThanOrEqual(w.endIndex);
            expect(w.startIndex).toBeGreaterThan(10); // the last screenful, not the whole transcript
        });

        it("a viewport of no height past the end still has the last row", () => {
            let s = build();
            s = apply(s, { type: "Scrolled", scrollTop: 9000, viewportPx: 0 });
            expect(windowRange(s).endIndex).toBe(19);
        });
    });

    describe("no-op short-circuits return the same state reference", () => {
        it("Scrolled / ScrollMarginChanged / RowMeasured idempotence", () => {
            let s = initialState();
            s = apply(s, { type: "NodesChanged", orderedIds: ["a"] });
            s = apply(s, { type: "Scrolled", scrollTop: 10, viewportPx: 100 });
            expect(update(s, { type: "Scrolled", scrollTop: 10, viewportPx: 100 }).state).toBe(s);
            s = apply(s, { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: 24 });
            expect(update(s, { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: 24 }).state).toBe(s);
            expect(update(s, { type: "ExpansionResolved", nodeId: "a", to: { open: false } }).state).toBe(s); // already collapsed
            // EstimateSet with the same value is also a no-op (same ref).
            s = apply(s, { type: "EstimateSet", nodeId: "a", state: "expanded", cssPx: 200 });
            expect(update(s, { type: "EstimateSet", nodeId: "a", state: "expanded", cssPx: 200 }).state).toBe(s);
        });
    });
});

describe("RowsMeasured", () => {
    const base = (): AgentPaneLayoutState => apply(initialState(), { type: "NodesChanged", orderedIds: ["a", "b", "c"] });
    const rows = [
        { nodeId: "a", state: "collapsed" as const, cssPx: 30 },
        { nodeId: "gone", state: "collapsed" as const, cssPx: 40 },
        { nodeId: "b", state: "expanded" as const, cssPx: 120 },
        { nodeId: "c", state: "collapsed" as const, cssPx: Number.NaN },
        { nodeId: "a", state: "collapsed" as const, cssPx: 35 },
    ];

    it("gives the same state and events as the same RowMeasured commands one by one", () => {
        let s = base();
        const events = [];
        for (const r of rows) {
            const res = update(s, { type: "RowMeasured", ...r });
            s = res.state;
            events.push(...res.events);
        }
        const batched = update(base(), { type: "RowsMeasured", rows });
        expect(batched.events).toEqual(events);
        expect(batched.state.heights).toEqual(s.heights);
        expect(positions(batched.state)).toEqual(positions(s));
    });

    it("returns the same state when nothing changes", () => {
        const s = apply(base(), { type: "RowMeasured", nodeId: "a", state: "collapsed", cssPx: 30 });
        const res = update(s, { type: "RowsMeasured", rows: [{ nodeId: "a", state: "collapsed", cssPx: 30 }] });
        expect(res.state).toBe(s);
        expect(res.events).toEqual([]);
    });

    it("leaves the previous state's heights untouched", () => {
        const s = base();
        const before = new Map(s.heights);
        update(s, { type: "RowsMeasured", rows: [{ nodeId: "a", state: "collapsed", cssPx: 99 }] });
        expect(s.heights).toEqual(before);
    });
});

describe("a command type the reducer does not know", () => {
    // An older frontend can meet a command from a newer srv: the pane must go on.
    const unknown = (type: string) => ({ type }) as unknown as AgentPaneLayoutCommand;

    it("leaves the state as it is, emits nothing, logs the type once, and does not throw", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        try {
            const s = initialState();
            for (let i = 0; i < 3; i++) {
                const r = update(s, unknown("LayoutFutureCommand"));
                expect(r.state).toBe(s);
                expect(r.events).toEqual([]);
            }
            const lines = warn.mock.calls.map((c) => String(c[0]));
            expect(lines.filter((l) => l.includes("LayoutFutureCommand"))).toHaveLength(1);
        } finally {
            warn.mockRestore();
        }
    });

    it("does not take a name from Object.prototype for a handler", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        try {
            const s = initialState();
            for (const t of ["constructor", "toString", "hasOwnProperty", "__proto__"]) {
                expect(update(s, unknown(t))).toEqual({ state: s, events: [] });
            }
        } finally {
            warn.mockRestore();
        }
    });
});
