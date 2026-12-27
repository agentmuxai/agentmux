// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Agent-pane layout state machine — Slice #11.
 *
 * Owns the deterministic layout model for the agent document's
 * VIRTUALIZED region: per-row in-flow heights (measured + estimated,
 * keyed by expansion state), unified expansion state, zoom, and the
 * scroll viewport. Rendered positions are a PURE prefix-sum projection,
 * so consecutive row slots are flush by construction and overlap is
 * impossible — the bug class behind #1231 / #1233 / #1235.
 *
 * Spec: docs/specs/SPEC_AGENT_PANE_LAYOUT_REDUCER_2026_06_02.md.
 * Conventions: docs/specs/frontend-reducer-conventions-2026-05-03.md.
 *
 * Phase 0 (this file's slice): pure core + store + tests, NO render-path
 * wiring and NO behaviour change. Phases 1–4 wire it in (see spec §6).
 *
 * Invariants (proven by reducer.test.ts):
 *   INV-1  positions() is a prefix-sum of in-flow heights, one ROW_GAP_PX
 *          apart → start[i+1] === end[i] + ROW_GAP_PX.
 *   INV-2  heights/positions are unzoomed CSS px; `ZoomChanged` never relayouts.
 *   INV-3  measurements are keyed by (nodeId, ExpansionState) — an expanded
 *          measurement never contaminates the collapsed slot.
 */

/** In-flow footprint state — the only thing that drives the prefix-sum.
 *  Hover-peek "overlay" is presentational (absolute layer, summary stays
 *  in flow), so it is NOT a layout input. Layout is binary. */
export type ExpansionState = "collapsed" | "expanded";

/** Why a row is open (decided by `rowDisclosure()` in
 *  frontend/app/view/agent/virtualization/disclosure.ts and sent here with
 *  `ExpansionResolved`):
 *  - `pin`     — user explicitly pinned it open.
 *  - `auto`    — open because the tool is running, or because the row is in
 *                `documentState.heldOpenNodes` (held open after arriving live,
 *                until it scrolls off).
 *  - `default` — open by KIND default (agent_message, normal markdown / user
 *                message, subagent link, open section) rather than by a user or
 *                lifecycle action. Added in Phase 1 so default-open kinds are
 *                modeled (Phase 0 assumed default-closed).
 *  Collapsed rows are stored as ABSENT from the expansion map, keeping it small. */
export type Expansion =
    | { open: false }
    | { open: true; via: "pin" | "auto" | "default" };

export const COLLAPSED: Expansion = { open: false };

/** Measured/estimated CSS-px height per in-flow state (INV-3).
 *  `undefined` = not yet measured/estimated for that state. */
export interface RowHeight {
    collapsed?: number;
    expanded?: number;
}

export interface AgentPaneLayoutState {
    /** INV-2: layout is zoom-INVARIANT; this only scales the final render. */
    readonly zoom: number;
    /** FULL virtualized-region node ids, in order (not just the visible window). */
    readonly orderedIds: ReadonlyArray<string>;
    /** Membership index over `orderedIds`, kept in lockstep by `NodesChanged`.
     *  O(1) guard so a late `RowMeasured` for an already-removed id is dropped
     *  instead of re-entering the heights map and surviving the next prune. */
    readonly idSet: ReadonlySet<string>;
    /** Open rows only (collapsed === absent). */
    readonly expansion: ReadonlyMap<string, Expansion>;
    /** Measured heights, per state, unzoomed CSS px. */
    readonly heights: ReadonlyMap<string, RowHeight>;
    /** Estimator output, per state — fallback when unmeasured. */
    readonly estimates: ReadonlyMap<string, RowHeight>;
    /** Unzoomed CSS px — windowing input. */
    readonly scrollTop: number;
    /** Scroll-container clientHeight ÷ zoom (unzoomed CSS px). */
    readonly viewportPx: number;
    /** Header offset above the virtualized region (unzoomed CSS px). */
    readonly scrollMarginPx: number;
    /** Extra rows rendered beyond the viewport, each side. */
    readonly overscan: number;
    /** Extra height rendered beyond the viewport, each side, whatever the rows' heights: the window covers at
     *  least this much past each edge, so a viewport that grows before the window catches up (the composer
     *  emptying on send) still lands on rendered rows. */
    readonly overscanPx: number;
}

/** Height used when a row has neither a measurement nor an estimate for its
 *  current state. Matches the historical `estimateSize` fallback. */
export const DEFAULT_ROW_PX = 32;

/**
 * Space after every virtualized row (unzoomed CSS px). Must equal the
 * streaming buffer's flex `gap` (`.agent-document-streaming-buffer`,
 * `_document.scss`; reducer.test.ts checks the two agree): then a node that
 * migrates from the buffer into the virtualized head lands at exactly the
 * position it had, and the content below it does not move — Phase 3 of
 * SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md (invariant 3,
 * "no jump"). Before this the head packed rows flush, so every migration
 * pulled everything below up by this much per row.
 */
export const ROW_GAP_PX = 4;
const DEFAULT_OVERSCAN = 3;
/**
 * Half as tall as the composer at its largest with a row of attachments. A viewport that grows beyond this before
 * the window catches up (the composer emptying on a send) lands on the placeholders just past the window
 * (`virtualization/skeleton-band.ts`), which draw a row's shape until the real row is mounted a frame later.
 *
 * Why not more: every mounted row is page content, and what a frame costs follows how much content the window
 * carries, whichever pane changes (the layer pass is about 0.7 to 1.2 microseconds an element, each frame, in every
 * pane). At 600 px and 5 rows a tiled pane mounted several times what it showed; 300 px and 3 rows took 23 to 29%
 * of the page's elements off, the layer pass from 12.8 to 8 ms and the main frame from 22 to 15 ms on twenty
 * streaming panes, with no blank stretch while scrolling fast.
 */
const DEFAULT_OVERSCAN_PX = 300;

export const initialState = (): AgentPaneLayoutState => ({
    zoom: 1,
    orderedIds: [],
    idSet: new Set(),
    expansion: new Map(),
    heights: new Map(),
    estimates: new Map(),
    scrollTop: 0,
    viewportPx: 0,
    scrollMarginPx: 0,
    overscan: DEFAULT_OVERSCAN,
    overscanPx: DEFAULT_OVERSCAN_PX,
});

export type AgentPaneLayoutCommand =
    // ── document shape ──────────────────────────────────────────────
    | { type: "NodesChanged"; orderedIds: ReadonlyArray<string> }
    // ── expansion (unified; replaces the scattered component signals) ─
    // Set a row's expansion to a fully-resolved value. The Phase-1 wiring
    // computes `currentExpansion(node, documentState)` (which already encodes
    // the pin > auto > default precedence per kind) and pushes it here, so the
    // slice mirrors the rendered open/closed state from one source. A user
    // toggle changes `documentState` and arrives here, not as its own command.
    | { type: "ExpansionResolved"; nodeId: string; to: Expansion }
    // Several rows resolved at once, each as ExpansionResolved: one copy and one relayout.
    | { type: "ExpansionsResolved"; rows: ReadonlyArray<{ nodeId: string; to: Expansion }> }
    // ── measurement ingest (normalized ÷zoom at the boundary) ───────
    | { type: "RowMeasured"; nodeId: string; state: ExpansionState; cssPx: number }
    // Several rows measured in one ResizeObserver callback, applied in order
    // as RowMeasured each: one heights copy and one relayout for all of them.
    | { type: "RowsMeasured"; rows: ReadonlyArray<{ nodeId: string; state: ExpansionState; cssPx: number }> }
    | { type: "EstimateSet"; nodeId: string; state: ExpansionState; cssPx: number }
    // Several estimates at once, each as EstimateSet: one copy and one relayout. A page of History
    // brings thousands of rows, and one command each makes the feed quadratic.
    | { type: "EstimatesSet"; rows: ReadonlyArray<{ nodeId: string; state: ExpansionState; cssPx: number }> }
    | { type: "MeasurementInvalidated"; nodeId: string }
    // ── viewport / zoom ─────────────────────────────────────────────
    | { type: "Scrolled"; scrollTop: number; viewportPx: number }
    | { type: "ScrollMarginChanged"; px: number }
    | { type: "ZoomChanged"; zoom: number };

export type AgentPaneLayoutEvent =
    // `delta` is SLOT-SPECIFIC: `cssPx - priorHeightFor(nodeId, state)` for the
    // measured `state` only. It equals the row's change in prefix-sum
    // contribution ONLY when `state === inFlowState(expansion.get(nodeId))`
    // (i.e. the measured slot is the one currently rendered). A consumer must
    // NOT add `delta` to `totalSize` unconditionally — recompute from the
    // selectors, or gate on the current in-flow state first.
    | { type: "row-measured"; nodeId: string; state: ExpansionState; delta: number }
    | { type: "expansion-changed"; nodeId: string; from: Expansion; to: Expansion }
    | { type: "measurement-invalidated"; nodeId: string }
    | { type: "zoom-changed-no-relayout"; zoom: number }
    | { type: "ids-pruned"; removed: number }
    | { type: "command-dropped"; reason: string };

export interface ReducerResult {
    state: AgentPaneLayoutState;
    events: AgentPaneLayoutEvent[];
}

/** Pure: current in-flow footprint of a row from its expansion value. */
export const inFlowState = (e: Expansion | undefined): ExpansionState =>
    e?.open ? "expanded" : "collapsed";

/** Pure: are two expansion values equal? */
export function expansionEq(a: Expansion, b: Expansion): boolean {
    if (!a.open && !b.open) return true;
    return a.open && b.open && a.via === b.via;
}
