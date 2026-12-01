// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The composer strip's row layout: pure functions of measured widths (composer-row-layout.ts). */

import { describe, expect, it } from "vitest";

import {
    buildRows,
    computeBalancedLeftKeys,
    computeComposerRows,
    computeStatsInline,
    edgeOrderer,
    fallbackLayout,
    measuredLayout,
    orderKeysForEdgePriority,
    rowCountFor,
    rowsCost,
    visibleSlots,
    type ComposerRow,
    type LayoutSlot,
} from "./composer-row-layout";

/**
 * Coverage for Rev 6's real-width zone-balancing search (see the Rev 6 paragraph in
 * composer-row-layout.ts and
 * docs/specs/SPEC_COMPOSER_STRIP_DYNAMIC_BALANCE_2026_08_24.md) — pure,
 * so these run without needing a real layout engine to produce widths
 * (unlike the component itself, which falls back to the fixed `side`
 * pairing under JSDOM's always-zero widths — see AgentComposerStrip.tsx's
 * `layout` memo).
 */
describe("computeBalancedLeftKeys", () => {
    it("returns an empty set when there are no movable slots", () => {
        expect(computeBalancedLeftKeys([], 90)).toEqual(new Set());
    });

    it("puts the sole movable slot on the left rather than leaving it empty", () => {
        // Every other subset is either empty (skipped — the caller's own
        // "never a dead zone" override handles the resulting all-right
        // case) or this one; nothing else to compare against.
        const result = computeBalancedLeftKeys([{ key: "a", width: 10 }], 100);
        expect(result).toEqual(new Set(["a"]));
    });

    it("picks the smaller-diff single-item split over grouping both together, first-found wins a tie", () => {
        // a=100, b=10, fixedRight=0. {a} alone: diff=|100-10|=90. {b}
        // alone: diff=|10-100|=90 (a tie with {a} alone). {a,b} together:
        // diff=|110-0|=110 (worse). Ties resolve to whichever subset the
        // brute force reaches first (ascending bitmask order) — pinning
        // that here makes the tie-break behavior explicit and regression-
        // tested, not incidental.
        const result = computeBalancedLeftKeys(
            [
                { key: "a", width: 100 },
                { key: "b", width: 10 },
            ],
            0,
        );
        expect(result).toEqual(new Set(["a"]));
    });

    it("finds the true minimum-diff split across more than 2 movable slots, even when it splits an otherwise-plausible pairing", () => {
        // Modeling the real reported shape (runtime trigger + ctx group +
        // auth tag, hostShell fixed right) with representative widths.
        // runtime=130, ctx=170, auth=55, hostShell(fixed right)=90.
        // Every 2-way split of {runtime, ctx, auth}:
        //   {runtime}       -> left=130, right=90+225=315, diff=185
        //   {ctx}           -> left=170, right=90+185=275, diff=105
        //   {runtime,ctx}   -> left=300, right=90+55 =145, diff=155
        //   {auth}          -> left=55,  right=90+300=390, diff=335
        //   {runtime,auth}  -> left=185, right=90+170=260, diff=75
        //   {ctx,auth}      -> left=225, right=90+130=220, diff=5   <- best
        //   {runtime,ctx,auth} -> left=355, right=90,       diff=265
        // The true optimum (ctx+auth) is NOT the "runtime+ctx together"
        // pairing Rev 5's fixed semantic grouping used — real widths, not
        // a semantic label, decide the split, which is the entire point
        // of this revision.
        const result = computeBalancedLeftKeys(
            [
                { key: "runtime", width: 130 },
                { key: "ctx", width: 170 },
                { key: "auth", width: 55 },
            ],
            90,
        );
        expect(result).toEqual(new Set(["ctx", "auth"]));
    });
});

/**
 * Coverage for Rev 7's row-building (see composer-row-layout.ts's Rev 7 header
 * comment, `computeComposerRows`'s own doc comment, and
 * docs/specs/SPEC_COMPOSER_STRIP_ROW_BASED_LAYOUT_2026_08_26.md) — pure,
 * same rigor as `computeBalancedLeftKeys`'s own tests above. §7.2's
 * explicit invariant test (last in this block) is the one thing missing
 * from every prior revision's test suite — see
 * docs/retro/retro-composer-strip-one-sided-lines-misdiagnosis-2026-08-26.md
 * for why that gap let the one-sided-lines bug through six revisions.
 */
describe("computeComposerRows", () => {
    it("delegates to computeBalancedLeftKeys for a single row when everything fits", () => {
        const slots = [
            { key: "a", width: 50 },
            { key: "hostShell", width: 30 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 200, 5);
        expect(rows).toEqual([{ left: ["a"], right: ["hostShell"] }]);
    });

    it("builds width-paired rows (widest-with-narrowest) when the pool needs more than one line, even slot count", () => {
        const slots = [
            { key: "w1", width: 100 },
            { key: "w2", width: 80 },
            { key: "w3", width: 60 },
            { key: "hostShell", width: 50 },
        ];
        // totalWidth = 290 + 3*5 = 305, past availableWidth=200 — forces
        // the multi-row path. Both generated pairs still fit within 200
        // (w1+hostShell+gap=155, w2+w3+gap=145), so parity holds cleanly
        // — a per-pair-capacity failure is exercised by its own dedicated
        // test below instead (Codex P1, PR #2812).
        const rows = computeComposerRows(slots, "hostShell", 200, 5);
        // Sorted descending [w1,w2,w3,hostShell]; two-pointer pairs
        // (w1,hostShell) and (w2,w3); hostShell's pair reoriented to the
        // END. Every row has both sides filled — the core invariant,
        // asserted directly (spec §1), not inferred from a total-width
        // comparison the way every prior revision's own acceptance
        // criteria did.
        expect(rows).toEqual([
            { left: ["w2"], right: ["w3"] },
            { left: ["w1"], right: ["hostShell"] },
        ]);
        for (const row of rows) {
            expect(row.left.length).toBeGreaterThan(0);
            expect(row.right.length).toBeGreaterThan(0);
        }
    });

    it("leaves exactly ONE row as the allowed singleton exception when the total slot count is odd", () => {
        const slots = [
            { key: "w1", width: 100 },
            { key: "w2", width: 60 },
            { key: "hostShell", width: 50 },
        ];
        // availableWidth=180: past the single-row total (210+10=220), but
        // still enough for the w1+hostShell pair (100+50+5=155) to fit.
        const rows = computeComposerRows(slots, "hostShell", 180, 5);
        // w1 pairs with hostShell (widest+narrowest among the 3), leaving
        // w2 as the odd one out — reoriented so hostShell's row is last.
        expect(rows).toEqual([
            { left: ["w2"], right: [] },
            { left: ["w1"], right: ["hostShell"] },
        ]);
        const oneSided = rows.filter((r) => r.left.length === 0 || r.right.length === 0);
        expect(oneSided).toHaveLength(1);
    });

    it("reorients hostShell to the right side even when it sorts as the WIDER element of its pair", () => {
        // hostShell(200) is the single widest slot here, so the two-pointer
        // walk initially pairs it as the "a" (left) position with w2 (the
        // narrowest) — this test exercises the swap branch specifically,
        // not just the already-oriented case the previous two tests cover.
        const slots = [
            { key: "hostShell", width: 200 },
            { key: "w1", width: 100 },
            { key: "w2", width: 50 },
        ];
        // availableWidth=300: past the single-row total (350+10=360), but
        // still enough for the hostShell+w2 pair (200+50+5=255) to fit.
        const rows = computeComposerRows(slots, "hostShell", 300, 5);
        expect(rows).toEqual([
            { left: ["w1"], right: [] },
            { left: ["w2"], right: ["hostShell"] },
        ]);
    });

    it("degenerate case: only hostShell exists — one row, left empty, right = [hostShell]", () => {
        const rows = computeComposerRows([{ key: "hostShell", width: 50 }], "hostShell", 1000, 5);
        expect(rows).toEqual([{ left: [], right: ["hostShell"] }]);
    });

    it("returns an empty row list for an empty slot pool", () => {
        expect(computeComposerRows([], "hostShell", 1000, 5)).toEqual([]);
    });

    // Codex P1, PR #2812: the two-pointer walk used to pair widest-with-
    // narrowest unconditionally, even when the pair's combined width
    // didn't fit `availableWidth` — the returned row object had both
    // sides "filled," but the real rendered line still overflowed onto
    // two physical lines via the row's own `flex-wrap`, reproducing the
    // one-sided-lines bug through a different mechanism than the one this
    // revision set out to fix. `availableWidth=10` here is genuinely too
    // small for ANY two of these slots to share a line — no pairing can
    // satisfy both "fits" and "paired," so every slot must fall back to
    // its own one-sided row (a third, physical-capacity exception to
    // spec §1, alongside the odd-count and degenerate cases).
    it("falls back to one-sided rows when no candidate pair fits within availableWidth (Codex P1, PR #2812)", () => {
        const slots = [
            { key: "slot0", width: 500 },
            { key: "slot1", width: 10 },
            { key: "slot2", width: 10 },
            { key: "hostShell", width: 10 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 10, 5);
        expect(rows).toEqual([
            { left: ["slot0"], right: [] },
            { left: ["slot1"], right: [] },
            { left: ["slot2"], right: [] },
            { left: [], right: ["hostShell"] },
        ]);
    });

    // #2812: the single-row fit check only summed slot widths, never the
    // stats zone that shares the same physical line as a third flex child
    // whenever `rows().length === 1` (spec §3.4). Slots alone fitting
    // `availableWidth` doesn't mean slots-plus-stats do — a `reservedWidth`
    // parameter once closed that gap; it has since been removed (below).
    it("decides row membership from slot widths alone — the stats zone can no longer force a slot split (supersedes Codex P1, PR #2812)", () => {
        // User-reported regression: with live stats ticking, the strip
        // jumped straight from 1 visual line to 3 (2 slot rows + the
        // stats' own dedicated line) — reservedWidth forcing the SLOT
        // split skipped the strictly-better middle tier of "slots on
        // one line, stats evicted to their own line below" (2 lines).
        // computeComposerRows now takes no reservedWidth; whether the
        // stats zone SHARES the single row is the component's own
        // separate `statsInline` decision.
        const slots = [
            { key: "a", width: 30 },
            { key: "b", width: 20 },
            { key: "hostShell", width: 10 },
        ];
        // Slots alone: 30+20+10 + 2*5(gap) = 70, fits within 80 —
        // single row, regardless of any stats zone.
        expect(computeComposerRows(slots, "hostShell", 80, 5)).toHaveLength(1);
    });

    // The explicit invariant test missing from every prior revision (see
    // this describe block's own doc comment): for ANY combination of
    // slot widths, across both the single-row and multi-row paths, the
    // number of one-sided rows must never exceed the mathematically-
    // justified maximum — 1 if the total slot count is odd (the one
    // named singleton exception, which also covers the n=1 degenerate
    // case, itself odd), 0 if even. This is the direct, mechanical
    // version of the requirement the user had to spell out by hand
    // ("2 lines should have 4 filled sections") — a test that checks
    // this exact property would have caught the bug this revision fixes.
    //
    // Every `availableWidth` below is chosen large enough that every
    // generated pair also satisfies per-pair capacity — the regime this
    // UI actually runs in (pane widths are hundreds of pixels; individual
    // slot widths are tens of pixels). The case where capacity genuinely
    // can't be satisfied (and this parity invariant necessarily doesn't
    // hold) has its own dedicated test above, not a generalized property.
    it.each([
        { widths: [100, 80, 60, 50], availableWidth: 200 },
        { widths: [100, 80, 60, 50], availableWidth: 1000 },
        { widths: [100, 60, 50], availableWidth: 180 },
        { widths: [10, 10, 10, 10, 10], availableWidth: 60 },
        { widths: [500, 10, 10, 10], availableWidth: 530 },
        { widths: [50], availableWidth: 10 },
    ])("no more than the mathematically-allowed one-sided rows for widths=$widths, availableWidth=$availableWidth", ({ widths, availableWidth }) => {
        const slots = widths.map((width, i) => ({ key: i === widths.length - 1 ? "hostShell" : `slot${i}`, width }));
        const rows = computeComposerRows(slots, "hostShell", availableWidth, 5);
        const oneSidedCount = rows.filter((r) => r.left.length === 0 || r.right.length === 0).length;
        const maxAllowed = slots.length % 2 === 1 ? 1 : 0;
        expect(oneSidedCount).toBeLessThanOrEqual(maxAllowed);
    });
});

/**
 * Rev 8 (2026-08-29, user-directed): the model selector (`runtime`) and
 * the Shell toggle (`hostShell`) must never travel as the pane resizes.
 * Both anchor to the BOTTOM row — nearest the composer input — with the
 * model selector on its left and Shell on its right. In the single-row
 * case there is no "bottom," so the constraint degrades to its positional
 * meaning: outermost-left and outermost-right of the one row.
 *
 * This deliberately reverses the "the model selector moving sides is
 * acceptable" call recorded in
 * docs/retro/retro-composer-strip-one-sided-lines-misdiagnosis-2026-08-26.md
 * step 3, which dismissed it once as cosmetic.
 */
describe("computeComposerRows — anchored model selector + Shell (Rev 8)", () => {
    const lastRow = (rows: ComposerRow[]) => rows[rows.length - 1];

    it("single row: the model selector is the outermost LEFT occupant, Shell the outermost RIGHT", () => {
        const slots = [
            { key: "runtime", width: 60 },
            { key: "auth", width: 40 },
            { key: "ctx", width: 40 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 500, 5, "runtime");
        expect(rows).toHaveLength(1);
        expect(rows[0].left[0]).toBe("runtime");
        expect(rows[0].right[rows[0].right.length - 1]).toBe("hostShell");
    });

    it("single row: the model selector stays LEFT even when pure width-balance would move it right", () => {
        // Widths chosen so the UNANCHORED balancer genuinely prefers
        // runtime on the right: one wide passive slot alone on the left
        // (100) balances runtime+hostShell (10+10) better than any split
        // that keeps runtime left. That's exactly the "model selector
        // travelled sides" regression the retro dismissed as cosmetic and
        // this constraint now forbids.
        const slots = [
            { key: "runtime", width: 10 },
            { key: "wide", width: 100 },
            { key: "hostShell", width: 10 },
        ];
        const unanchored = computeComposerRows(slots, "hostShell", 500, 5);
        expect(unanchored[0].left).not.toContain("runtime");
        expect(unanchored[0].right).toContain("runtime");

        const anchored = computeComposerRows(slots, "hostShell", 500, 5, "runtime");
        expect(anchored[0].left[0]).toBe("runtime");
        expect(anchored[0].right.at(-1)).toBe("hostShell");
    });

    it("multi-row: the anchors are reserved as the LAST row, model selector left / Shell right", () => {
        const slots = [
            { key: "runtime", width: 60 },
            { key: "w1", width: 100 },
            { key: "w2", width: 80 },
            { key: "w3", width: 40 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 200, 5, "runtime");
        // Anchors outermost on the last row; a row that fits beside them may share it (Rev 10).
        expect(lastRow(rows).left[0]).toBe("runtime");
        expect(lastRow(rows).right.at(-1)).toBe("hostShell");
    });

    it("multi-row: neither anchor ever appears in any row but the last", () => {
        const slots = [
            { key: "runtime", width: 60 },
            { key: "w1", width: 100 },
            { key: "w2", width: 80 },
            { key: "w3", width: 40 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 200, 5, "runtime");
        for (const row of rows.slice(0, -1)) {
            expect([...row.left, ...row.right]).not.toContain("runtime");
            expect([...row.left, ...row.right]).not.toContain("hostShell");
        }
    });

    it("reserving exactly two anchors preserves parity — the singleton budget is unchanged", () => {
        // 5 slots (odd) → still at most ONE one-sided row, even though 2
        // of them are now reserved out of the pairing pool. Reserving a
        // PAIR can't flip the remainder's parity; that's why the anchor
        // constraint doesn't weaken spec §1.
        const slots = [
            { key: "runtime", width: 60 },
            { key: "w1", width: 100 },
            { key: "w2", width: 80 },
            { key: "w3", width: 40 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 200, 5, "runtime");
        const oneSided = rows.filter((r) => r.left.length === 0 || r.right.length === 0);
        expect(oneSided.length).toBeLessThanOrEqual(1);
    });

    it("keeps the anchors on ONE row even when they cannot fit side by side (reagent P1, PR #2839)", () => {
        // runtime(120) + hostShell(120) + gap(5) = 245 > availableWidth
        // 200. An earlier revision split these into two adjacent one-sided
        // rows via the generic physical-capacity exception — but only the
        // LAST row is hoisted out of the render's <For>, so that put
        // `runtime` back inside it and destroyed AgentRuntimeDropup on any
        // resize across the split boundary. The row's own flex-wrap
        // renders the same two visual lines without moving either anchor
        // between DOM subtrees, so the row must stay singular here.
        const slots = [
            { key: "runtime", width: 120 },
            { key: "w1", width: 100 },
            { key: "w2", width: 90 },
            { key: "hostShell", width: 120 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 200, 5, "runtime");
        expect(rows[rows.length - 1]).toEqual({ left: ["runtime"], right: ["hostShell"] });
    });

    it("the anchors share exactly one row at EVERY width, so neither can change rows on resize", () => {
        // The property the P1 above is really about: sweep a wide range of
        // available widths and assert the anchors are always together on
        // the final row. If that holds everywhere, no resize can ever move
        // them between the hoisted element and a <For> index.
        const slots = [
            { key: "runtime", width: 120 },
            { key: "w1", width: 100 },
            { key: "w2", width: 90 },
            { key: "auth", width: 40 },
            { key: "hostShell", width: 120 },
        ];
        for (const availableWidth of [1000, 700, 500, 400, 300, 240, 200, 150, 100, 50]) {
            const rows = computeComposerRows(slots, "hostShell", availableWidth, 5, "runtime");
            const last = rows[rows.length - 1];
            expect(last.left).toContain("runtime");
            expect(last.right).toContain("hostShell");
            for (const r of rows.slice(0, -1)) {
                expect([...r.left, ...r.right]).not.toContain("runtime");
                expect([...r.left, ...r.right]).not.toContain("hostShell");
            }
        }
    });

    it("falls back to the pre-anchor behavior when the model selector is absent (controls hidden)", () => {
        const slots = [
            { key: "w1", width: 100 },
            { key: "w2", width: 80 },
            { key: "w3", width: 60 },
            { key: "hostShell", width: 50 },
        ];
        // Same pool, same widths, with and without an anchorLeftKey that
        // matches nothing — identical output, so hiding the runtime slot
        // can never change how the remaining slots lay out.
        expect(computeComposerRows(slots, "hostShell", 200, 5, "runtime")).toEqual(
            computeComposerRows(slots, "hostShell", 200, 5),
        );
    });

    it("keeps Shell rightmost on the last row across a wide→narrow→wide round-trip", () => {
        // Round-trip, not a one-way sweep — the exact verification shape
        // PR #2814's one-way-trap regression proved is necessary here.
        const slots = [
            { key: "runtime", width: 60 },
            { key: "w1", width: 100 },
            { key: "w2", width: 80 },
            { key: "hostShell", width: 50 },
        ];
        const wide = computeComposerRows(slots, "hostShell", 500, 5, "runtime");
        const narrow = computeComposerRows(slots, "hostShell", 200, 5, "runtime");
        const wideAgain = computeComposerRows(slots, "hostShell", 500, 5, "runtime");

        expect(wide).toEqual(wideAgain);
        expect(lastRow(wide).right.at(-1)).toBe("hostShell");
        expect(lastRow(narrow).right.at(-1)).toBe("hostShell");
        expect(lastRow(wide).left[0]).toBe("runtime");
        expect(lastRow(narrow).left[0]).toBe("runtime");
    });
});

/**
 * Second pinned pair — auth ("Logged in") / ctx (Compact) (Rev 9,
 * 2026-09-16, user-directed). Reproduces the actual reported defect: the
 * single-row balancer and the multi-row two-pointer pairing used to
 * disagree about which of `auth`/`ctx` goes left, so they swapped sides
 * exactly at whatever width crossed from one regime to the other. See
 * docs/specs/SPEC_COMPOSER_STRIP_AUTH_COMPACT_SIDE_STABILITY_2026_09_16.md.
 */
describe("computeComposerRows — pinned auth/ctx pair (Rev 9)", () => {
    const PAIR = [{ leftKey: "auth", rightKey: "ctx" }];

    it("single row: auth resolves left, ctx right — even when unconstrained balance would prefer the opposite", () => {
        // ctx (70) is wider than auth (20); with runtime/hostShell equal
        // (10 each), the OLD unconstrained brute force put the wider
        // slot (ctx) on whichever side minimized the diff — not
        // necessarily left. Pinning removes ctx/auth from that search
        // entirely, so the outcome no longer depends on their relative
        // widths at all.
        const slots = [
            { key: "runtime", width: 10 },
            { key: "auth", width: 20 },
            { key: "ctx", width: 70 },
            { key: "hostShell", width: 10 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 500, 5, "runtime", PAIR);
        expect(rows).toHaveLength(1);
        expect(rows[0].left).toContain("auth");
        expect(rows[0].right).toContain("ctx");
    });

    it("multi-row: auth and ctx share their own row, auth left / ctx right", () => {
        // availableWidth (150) is chosen to comfortably fit auth+ctx+gap
        // (95) on their own row while still forcing multi-row overall
        // (total pool width 215 > 150) — below 95 the pair itself can't
        // fit and splits instead (see the capacity tests further down).
        const slots = [
            { key: "runtime", width: 60 },
            { key: "auth", width: 20 },
            { key: "ctx", width: 70 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 150, 5, "runtime", PAIR);
        const authRow = rows.find((r) => r.left.includes("auth") || r.right.includes("auth"));
        expect(authRow).toEqual({ left: ["auth"], right: ["ctx"] });
    });

    it("no discontinuity at the single-row/multi-row boundary — the exact reported defect", () => {
        // Sweep availableWidth across the fit threshold for this fixed
        // slot set and assert auth/ctx's relative side NEVER changes,
        // including the two adjacent widths that straddle the boundary
        // itself (the actual "~342px" crossover in the bug report). Looks
        // across ALL rows rather than assuming auth/ctx share one — at the
        // narrowest widths swept here the pinned pair's own capacity check
        // (codex P1, PR #3282) legitimately splits them onto two separate
        // one-sided rows, which is still "no discontinuity": auth is
        // never found in a `.right` array, ctx is never found in a
        // `.left` array, regardless of row grouping.
        const slots = [
            { key: "runtime", width: 60 },
            { key: "auth", width: 20 },
            { key: "ctx", width: 70 },
            { key: "hostShell", width: 50 },
        ];
        const totalWidth = 60 + 20 + 70 + 50 + 3 * 5; // matches computeComposerRows' own gap accounting
        for (const availableWidth of [totalWidth + 50, totalWidth, totalWidth - 1, totalWidth - 20, 150, 90, 50]) {
            const rows = computeComposerRows(slots, "hostShell", availableWidth, 5, "runtime", PAIR);
            const authRow = rows.find((r) => r.left.includes("auth") || r.right.includes("auth"));
            const ctxRow = rows.find((r) => r.left.includes("ctx") || r.right.includes("ctx"));
            expect(authRow?.left).toContain("auth");
            expect(authRow?.right).not.toContain("auth");
            expect(ctxRow?.right).toContain("ctx");
            expect(ctxRow?.left).not.toContain("ctx");
        }
    });

    it("only auth present (ctx absent): falls through to the ordinary free pool, unchanged", () => {
        const slots = [
            { key: "runtime", width: 60 },
            { key: "auth", width: 20 },
            { key: "hostShell", width: 50 },
        ];
        expect(computeComposerRows(slots, "hostShell", 500, 5, "runtime", PAIR)).toEqual(
            computeComposerRows(slots, "hostShell", 500, 5, "runtime"),
        );
    });

    it("only ctx present (auth absent): falls through to the ordinary free pool, unchanged", () => {
        const slots = [
            { key: "runtime", width: 60 },
            { key: "ctx", width: 70 },
            { key: "hostShell", width: 50 },
        ];
        expect(computeComposerRows(slots, "hostShell", 500, 5, "runtime", PAIR)).toEqual(
            computeComposerRows(slots, "hostShell", 500, 5, "runtime"),
        );
    });

    it("hostShell stays the outermost/last occupant even with the pinned pair present", () => {
        const slots = [
            { key: "runtime", width: 60 },
            { key: "auth", width: 20 },
            { key: "ctx", width: 70 },
            { key: "w1", width: 100 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 90, 5, "runtime", PAIR);
        const last = rows[rows.length - 1];
        expect(last).toEqual({ left: ["runtime"], right: ["hostShell"] });
    });

    it("splits into two one-sided rows, preserving each member's own side, when the pair itself doesn't fit (codex P1, PR #3282)", () => {
        // auth(150) + ctx(150) + gap(5) = 305 > availableWidth 200 — the
        // pair can't fit side by side even on its own dedicated row. An
        // unconditional pair here would render as a logical
        // {left:[auth], right:[ctx]} row that the real CSS's flex-wrap
        // then silently breaks onto two physical one-sided lines anyway —
        // reproducing spec §1's one-sided-lines bug. Assert the DATA
        // already reflects two separate rows instead, each keeping its
        // member on its own originally-pinned side (auth stays in
        // `left`, ctx stays in `right` — not both collapsed to the
        // generic two-pointer walk's always-`left` singleton shape).
        const slots = [
            { key: "runtime", width: 60 },
            { key: "auth", width: 150 },
            { key: "ctx", width: 150 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 200, 5, "runtime", PAIR);
        const authRow = rows.find((r) => r.left.includes("auth") || r.right.includes("auth"));
        const ctxRow = rows.find((r) => r.left.includes("ctx") || r.right.includes("ctx"));
        expect(authRow).toEqual({ left: ["auth"], right: [] });
        expect(ctxRow).toEqual({ left: [], right: ["ctx"] });
        expect(authRow).not.toBe(ctxRow);
    });

    it("keeps the pair together when it fits, even though auth+ctx alone would overflow the FULL row (only the pinned pair's own width matters)", () => {
        // Sanity check that the capacity fix above didn't overcorrect: the
        // check is against the pinned pair's OWN combined width, not
        // against everything else that happens to also be on the line.
        const slots = [
            { key: "runtime", width: 60 },
            { key: "auth", width: 20 },
            { key: "ctx", width: 70 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 200, 5, "runtime", PAIR);
        const authRow = rows.find((r) => r.left.includes("auth") || r.right.includes("auth"));
        expect(authRow).toEqual({ left: ["auth"], right: ["ctx"] });
    });
});

/**
 * Edge priority for interactive elements (2026-08-26, user-directed
 * follow-up to Rev 7): on every rendered line, interactive elements
 * (buttons/dropdowns) sit flush against the strip's outer edges, with
 * passive/informational content (auth status, ctx text) placed inward.
 * Two mechanisms, both covered here: side-level ordering of whole slots
 * (`orderKeysForEdgePriority`), and side-dependent internal ordering of
 * the composite ctx/hostShell slots (Compact/Shell on the outer end).
 */
describe("computeComposerRows — rows that fit together share a line (Rev 10)", () => {
    const keysOf = (r: ComposerRow) => [...r.left, ...r.right].sort();

    it("packs a pane of seven small slots into two lines, not four", () => {
        // The operator's ~420 px pane: runtime, account, readout, context, view and Shell, all in compact forms.
        const slots = [
            { key: "runtime", width: 172 },
            { key: "auth", width: 24 },
            { key: "ctx", width: 120 },
            { key: "view", width: 150 },
            { key: "hostShell", width: 72 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 404, 8, "runtime", [{ leftKey: "auth", rightKey: "ctx" }]);
        expect(rows).toHaveLength(2);
        expect(keysOf(rows[1])).toEqual(["hostShell", "runtime"]);
        expect(keysOf(rows[0])).toEqual(["auth", "ctx", "view"]);
    });

    it("keeps the anchors on the last line and shares it only with what fits beside them", () => {
        const slots = [
            { key: "runtime", width: 100 },
            { key: "a", width: 40 },
            { key: "b", width: 150 },
            { key: "c", width: 150 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 320, 10, "runtime");
        const last = rows[rows.length - 1];
        expect(last.left[0]).toBe("runtime");
        expect(last.right.at(-1)).toBe("hostShell");
        for (const row of rows.slice(0, -1)) expect(keysOf(row)).not.toContain("runtime");
    });

    it("puts a merged row's right slots before Shell on the anchor line, so Shell stays outermost", () => {
        // The auth/ctx pair (222) fits beside the anchors (252) in 500 px; the wide slot fits nowhere with anything.
        const slots = [
            { key: "runtime", width: 172 },
            { key: "auth", width: 24 },
            { key: "ctx", width: 190 },
            { key: "wide", width: 300 },
            { key: "hostShell", width: 72 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 500, 8, "runtime", [{ leftKey: "auth", rightKey: "ctx" }]);
        const last = rows[rows.length - 1];
        expect(last.left[0]).toBe("runtime");
        expect(last.right).toEqual(["ctx", "hostShell"]);
        expect(rows.slice(0, -1).flatMap(keysOf)).toEqual(["wide"]);
    });

    it("balances the lines: of the ways to make two, the chip joins the anchors rather than the pair", () => {
        // 420 px: anchors 158, pair 240, chip 150. Anchors + pair (406) with the chip alone, or the pair + chip (398)
        // with the anchors alone, are lopsided; anchors + chip (316) with the pair (240) is the most even.
        const slots = [
            { key: "runtime", width: 100 },
            { key: "auth", width: 24 },
            { key: "ctx", width: 208 },
            { key: "view", width: 150 },
            { key: "hostShell", width: 50 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 420, 8, "runtime", [{ leftKey: "auth", rightKey: "ctx" }]);
        expect(rows).toHaveLength(2);
        expect(keysOf(rows[0])).toEqual(["auth", "ctx"]);
        expect(keysOf(rows[1])).toEqual(["hostShell", "runtime", "view"]);
        expect(rows[1].right.at(-1)).toBe("hostShell");
    });

    it("never builds a line wider than the strip when each row fits on its own", () => {
        const slots = [
            { key: "runtime", width: 120 },
            { key: "a", width: 90 },
            { key: "b", width: 90 },
            { key: "c", width: 90 },
            { key: "d", width: 90 },
            { key: "hostShell", width: 60 },
        ];
        const widths = new Map(slots.map((s) => [s.key, s.width]));
        const rows = computeComposerRows(slots, "hostShell", 300, 8, "runtime");
        for (const row of rows) {
            const keys = [...row.left, ...row.right];
            const total = keys.reduce((sum, k) => sum + widths.get(k)!, 0) + (keys.length - 1) * 8;
            expect(total).toBeLessThanOrEqual(300);
        }
        expect(rows.flatMap((r) => [...r.left, ...r.right]).sort()).toEqual(slots.map((s) => s.key).sort());
    });

    it("leaves rows alone when nothing fits beside another", () => {
        const slots = [
            { key: "runtime", width: 150 },
            { key: "a", width: 140 },
            { key: "b", width: 140 },
            { key: "hostShell", width: 120 },
        ];
        const rows = computeComposerRows(slots, "hostShell", 300, 8, "runtime");
        expect(rows.map(keysOf)).toEqual([["a", "b"], ["hostShell", "runtime"]]);
    });
});

describe("orderKeysForEdgePriority", () => {
    const isInteractive = (interactive: string[]) => (key: string) => interactive.includes(key);

    it("moves interactive slots to the FRONT on the left side (outermost = first)", () => {
        expect(orderKeysForEdgePriority(["auth", "ctx"], "left", isInteractive(["ctx"]))).toEqual(["ctx", "auth"]);
    });

    it("moves interactive slots to the BACK on the right side (outermost = last)", () => {
        expect(orderKeysForEdgePriority(["badge", "auth", "hostShell"], "right", isInteractive(["badge", "hostShell"]))).toEqual([
            "auth",
            "badge",
            "hostShell",
        ]);
    });

    it("is a stable partition — relative order within each group is preserved", () => {
        expect(orderKeysForEdgePriority(["a", "b", "c", "d"], "left", isInteractive(["b", "d"]))).toEqual(["b", "d", "a", "c"]);
        expect(orderKeysForEdgePriority(["a", "b", "c", "d"], "right", isInteractive(["a", "c"]))).toEqual(["b", "d", "a", "c"]);
    });

    it("leaves uniform groups untouched on either side", () => {
        expect(orderKeysForEdgePriority(["a", "b"], "left", () => false)).toEqual(["a", "b"]);
        expect(orderKeysForEdgePriority(["a", "b"], "right", () => true)).toEqual(["a", "b"]);
        expect(orderKeysForEdgePriority([], "left", () => true)).toEqual([]);
    });
});

/**
 * The stats-placement decision (ReAgent P2, PR #2817) — extracted as a
 * pure function precisely so this guard exists: this exact stats-width
 * math has regressed twice before (Codex P1 #2812's overflow, the
 * post-#2813 wrapper trap) with no automated coverage.
 */
describe("computeStatsInline", () => {
    it("keeps stats inline when slots-plus-stats-plus-gap fit the single row", () => {
        // slots 70 + stats 20 + gap 5 = 95 <= 100
        expect(computeStatsInline(1, 70, 20, 5, 100)).toBe(true);
    });

    it("evicts stats to their own line — WITHOUT splitting slots — when they no longer fit beside them (the 2-line middle tier)", () => {
        // slots 70 + stats 20 + gap 5 = 95 > 80, but the row count stays
        // 1: the caller's slot rows are untouched, only placement flips.
        expect(computeStatsInline(1, 70, 20, 5, 80)).toBe(false);
    });

    it("empty stats are always inline — an empty zone must never claim a line of its own", () => {
        // Regression shape of the post-#2813 wrapper trap: a zero-width
        // stats measurement must never flip placement, at ANY width.
        expect(computeStatsInline(1, 70, 0, 5, 80)).toBe(true);
        expect(computeStatsInline(1, 9999, 0, 5, 10)).toBe(true);
    });

    it("never inline once the slots themselves need multiple rows", () => {
        expect(computeStatsInline(2, 70, 20, 5, 1000)).toBe(false);
        expect(computeStatsInline(3, 70, 0, 5, 1000)).toBe(false);
    });

    it("boundary: exactly-fitting stats stay inline", () => {
        expect(computeStatsInline(1, 70, 25, 5, 100)).toBe(true);
        expect(computeStatsInline(1, 70, 26, 5, 100)).toBe(false);
    });
});

describe("rowsCost", () => {
    const widths = { ctx: 100, stats: 60, hostShell: 40 };

    it("is the row count when every row fits", () => {
        const rows: ComposerRow[] = [{ left: ["ctx"], right: ["hostShell"] }];
        expect(rowsCost(rows, widths, 8, 200)).toBe(1);
        expect(rowsCost(rows, widths, 8, 148)).toBe(1);
    });

    it("adds a fraction of a row for a row wider than the strip, by how far it overruns", () => {
        const rows: ComposerRow[] = [{ left: ["stats", "ctx"], right: [] }];
        // 60 + 8 + 100 = 168 in 150: 18 over.
        expect(rowsCost(rows, widths, 8, 150)).toBeCloseTo(1 + 18 / 150 / 2);
        // Compact slots overrun less, so the layout costs less.
        expect(rowsCost(rows, { ...widths, ctx: 70 }, 8, 150)).toBeLessThan(rowsCost(rows, widths, 8, 150));
    });

    it("counts at most half a row for each overflowing row", () => {
        const rows: ComposerRow[] = [{ left: ["ctx"], right: [] }, { left: ["stats"], right: [] }];
        expect(rowsCost(rows, widths, 8, 10)).toBe(3);
    });

    it("is the row count when the strip has no width yet", () => {
        expect(rowsCost([{ left: ["ctx"], right: [] }], widths, 8, 0)).toBe(1);
    });
});

describe("the strip's layout from its slots", () => {
    const slot = (key: string, side: "left" | "right", interactive = false): LayoutSlot => ({ key, side, interactive });
    const same = (r: ComposerRow): ComposerRow => r;
    const keysOf = (rows: ComposerRow[]) => rows.flatMap((r) => [...r.left, ...r.right]);

    it("shows one row by each slot's own side until it can measure", () => {
        const list = [slot("runtime", "left"), slot("auth", "right"), slot("ctx", "right")];
        expect(fallbackLayout(list, same)).toEqual({ rows: [{ left: ["runtime"], right: ["auth", "ctx"] }], statsInline: true });
    });

    it("moves the first right slot to the left when nothing is on the left", () => {
        const list = [slot("auth", "right"), slot("ctx", "right")];
        expect(fallbackLayout(list, same)).toEqual({ rows: [{ left: ["auth"], right: ["ctx"] }], statsInline: true });
    });

    it("counts a slot that measures nothing as taking no room, except Shell", () => {
        const list = [slot("runtime", "left"), slot("auth", "right"), slot("hostShell", "right")];
        expect(visibleSlots(list, { runtime: 40, auth: 0, hostShell: 0 }).map((s) => s.key)).toEqual(["runtime", "hostShell"]);
    });

    it("keeps the readout directly before the context reading, as one unit", () => {
        const list = [slot("runtime", "left"), slot("stats", "right"), slot("ctx", "right")];
        const widths = { runtime: 60, stats: 50, ctx: 50 };
        for (const width of [1000, 130, 90]) {
            for (const row of buildRows(list, widths, width, 8)) {
                for (const side of [row.left, row.right]) {
                    if (side.includes("ctx")) expect(side[side.indexOf("ctx") - 1]).toBe("stats");
                    else expect(side).not.toContain("stats");
                }
            }
        }
        // With no context reading the readout is a unit of its own.
        expect(keysOf(buildRows([list[0], list[1]], widths, 1000, 8)).sort()).toEqual(["runtime", "stats"]);
    });

    it("puts a slot the strip hides back on the last row, on its own side, after the rows are decided", () => {
        const list = [slot("runtime", "left"), slot("auth", "left"), slot("ctx", "right")];
        const widths = { runtime: 60, auth: 0, ctx: 50 };
        const withShed = measuredLayout(list, widths, 1000, 0, 8, same);
        const without = measuredLayout([list[0], list[2]], { runtime: 60, ctx: 50 }, 1000, 0, 8, same);
        expect(withShed.rows.length).toBe(without.rows.length);
        expect(withShed.rows.at(-1)!.left).toEqual([...without.rows.at(-1)!.left, "auth"]);
        expect(withShed.rows.at(-1)!.right).toEqual(without.rows.at(-1)!.right);
    });

    it("keeps the readout on the row's line only while slots and readout fit together", () => {
        const list = [slot("runtime", "left"), slot("ctx", "right")];
        const widths = { runtime: 60, ctx: 50 };
        expect(measuredLayout(list, widths, 400, 100, 8, same).statsInline).toBe(true);
        expect(measuredLayout(list, widths, 200, 100, 8, same).statsInline).toBe(false);
    });

    it("orders a row for its edges without changing which slots are on which side", () => {
        const list = [slot("runtime", "left", true), slot("auth", "left"), slot("ctx", "right"), slot("hostShell", "right", true)];
        const ordered = edgeOrderer(list)({ left: ["auth", "runtime"], right: ["hostShell", "ctx"] });
        expect([...ordered.left].sort()).toEqual(["auth", "runtime"]);
        expect([...ordered.right].sort()).toEqual(["ctx", "hostShell"]);
        expect(ordered.left[0]).toBe("runtime");
        expect(ordered.right.at(-1)).toBe("hostShell");
    });

    it("costs a layout by its rows", () => {
        const list = [slot("runtime", "left"), slot("ctx", "right")];
        const widths = { runtime: 60, ctx: 50 };
        expect(rowCountFor(list, widths, 1000, 8)).toBe(1);
        expect(rowCountFor(list, widths, 80, 8)).toBeGreaterThan(1);
    });
});
