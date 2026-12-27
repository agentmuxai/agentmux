// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pure reducer + selectors for the agent-pane layout slice (#11).
 * See ./types.ts for the invariants and
 * docs/specs/SPEC_AGENT_PANE_LAYOUT_REDUCER_2026_06_02.md.
 *
 * The reducer is total and pure: `(state, command) -> { state, events }`,
 * no I/O, no time, no mutation of inputs. No-ops return the SAME state
 * reference (so the store's projection-on-change differ short-circuits).
 */

import { pickHandler } from "@/util/handler-map";
import {
    AgentPaneLayoutCommand,
    AgentPaneLayoutEvent,
    AgentPaneLayoutState,
    COLLAPSED,
    DEFAULT_ROW_PX,
    ROW_GAP_PX,
    Expansion,
    ExpansionState,
    expansionEq,
    inFlowState,
    ReducerResult,
    RowHeight,
} from "./types";

// ── Internal helpers ─────────────────────────────────────────────────

/** A height is usable iff finite and STRICTLY positive. Zero is rejected on
 *  purpose: a real row is never 0 tall (it has at least a summary line), so a
 *  `getBoundingClientRect().height` of 0 is a transient bad read during
 *  mount/expansion — storing it is exactly the stale-`0` class behind the
 *  #1234 overlap. A rejected row keeps its estimate/default until a real >0
 *  measurement arrives. (codex P1 on #1236.) */
function isValidPx(n: number): boolean {
    return Number.isFinite(n) && n > 0;
}

/** Height the layout is CURRENTLY using for (nodeId, state): measured,
 *  else estimate, else default. Used to compute `row-measured` deltas. */
function layoutHeightFor(
    state: AgentPaneLayoutState,
    nodeId: string,
    st: ExpansionState,
): number {
    const measured = state.heights.get(nodeId)?.[st];
    if (measured != null) return measured;
    const est = state.estimates.get(nodeId)?.[st];
    if (est != null) return est;
    return DEFAULT_ROW_PX;
}

/** An expansion command targeting an id absent from the current document is
 *  dropped — otherwise it would write expansion that survives the next prune
 *  and re-enter stale when the id is re-added (same hazard the measurement
 *  guard covers). reagent P2 on #1236. */
function droppedUnknownExpansion(state: AgentPaneLayoutState): ReducerResult {
    return { state, events: [{ type: "command-dropped", reason: "expansion-unknown-id" }] };
}

/** Set each row's expansion, collapsing === deleting the key (default). A row absent from the
 *  document is dropped. `expansion` is copied once however many rows changed; nothing changed
 *  returns the SAME state. */
function resolveExpansions(
    state: AgentPaneLayoutState,
    rows: ReadonlyArray<{ nodeId: string; to: Expansion }>,
): ReducerResult {
    let expansion: Map<string, Expansion> | null = null;
    const events: AgentPaneLayoutEvent[] = [];
    for (const { nodeId, to } of rows) {
        if (!state.idSet.has(nodeId)) {
            events.push(...droppedUnknownExpansion(state).events);
            continue;
        }
        const from = (expansion ?? state.expansion).get(nodeId) ?? COLLAPSED;
        if (expansionEq(from, to)) continue;
        expansion ??= new Map(state.expansion);
        if (to.open) expansion.set(nodeId, to);
        else expansion.delete(nodeId);
        events.push({ type: "expansion-changed", nodeId, from, to });
    }
    return { state: expansion ? { ...state, expansion } : state, events };
}

/**
 * Apply row measurements in order, each under the same rules:
 * - Drop a measurement for an id not in the current document. A late
 *   ResizeObserver callback for an already-removed row would otherwise write
 *   a height back that survives the next prune (it'd re-enter with a stale
 *   measurement) (#1236).
 * - Drop a NaN/Infinity/non-positive height: it would poison every position
 *   downstream (INV-1).
 * - An unchanged height is a no-op; nothing changed returns the SAME state.
 * `heights` is copied once however many rows changed, so a batch costs one
 * copy and the store one relayout (RowsMeasured).
 */
function measureRows(
    state: AgentPaneLayoutState,
    rows: ReadonlyArray<{ nodeId: string; state: ExpansionState; cssPx: number }>,
): ReducerResult {
    let heights: Map<string, RowHeight> | null = null;
    let cur = state;
    const events: AgentPaneLayoutEvent[] = [];
    for (const row of rows) {
        if (!state.idSet.has(row.nodeId)) {
            events.push({ type: "command-dropped", reason: "measure-unknown-id" });
            continue;
        }
        if (!isValidPx(row.cssPx)) {
            events.push({ type: "command-dropped", reason: "invalid-measure-px" });
            continue;
        }
        if (cur.heights.get(row.nodeId)?.[row.state] === row.cssPx) continue;
        const delta = row.cssPx - layoutHeightFor(cur, row.nodeId, row.state);
        heights ??= new Map(state.heights);
        heights.set(row.nodeId, { ...heights.get(row.nodeId), [row.state]: row.cssPx });
        cur = { ...state, heights };
        events.push({ type: "row-measured", nodeId: row.nodeId, state: row.state, delta });
    }
    return { state: cur, events };
}

/** Write estimates, each under EstimateSet's rules (known id, a valid height, unchanged is a
 *  no-op). `estimates` is copied once however many rows changed. */
function estimateRows(
    state: AgentPaneLayoutState,
    rows: ReadonlyArray<{ nodeId: string; state: ExpansionState; cssPx: number }>,
): ReducerResult {
    let estimates: Map<string, RowHeight> | null = null;
    const events: AgentPaneLayoutEvent[] = [];
    for (const row of rows) {
        if (!state.idSet.has(row.nodeId)) {
            events.push({ type: "command-dropped", reason: "estimate-unknown-id" });
            continue;
        }
        if (!isValidPx(row.cssPx)) {
            events.push({ type: "command-dropped", reason: "invalid-estimate-px" });
            continue;
        }
        const prev = (estimates ?? state.estimates).get(row.nodeId);
        if (prev?.[row.state] === row.cssPx) continue;
        estimates ??= new Map(state.estimates);
        estimates.set(row.nodeId, { ...prev, [row.state]: row.cssPx });
    }
    return { state: estimates ? { ...state, estimates } : state, events };
}

// ── Reducer ──────────────────────────────────────────────────────────

type Cmd<T extends AgentPaneLayoutCommand["type"]> = Extract<AgentPaneLayoutCommand, { type: T }>;

type Handlers = {
    [T in AgentPaneLayoutCommand["type"]]: (state: AgentPaneLayoutState, command: Cmd<T>) => ReducerResult;
};

// Commands: one function each, picked by `update` through `HANDLERS`.

function onNodesChanged(state: AgentPaneLayoutState, command: Cmd<"NodesChanged">): ReducerResult {
    const next = command.orderedIds;
    const keep = new Set(next);
    let removed = 0;
    for (const id of state.orderedIds) if (!keep.has(id)) removed++;
    // Short-circuit ONLY on an element-wise identical array (same ids,
    // same order). A same-set-same-length permutation (reorder) is NOT
    // identical and must fall through so the new order is stored — do
    // not weaken this to a set/length check.
    let identical = next.length === state.orderedIds.length;
    if (identical) {
        for (let i = 0; i < next.length; i++) {
            if (next[i] !== state.orderedIds[i]) {
                identical = false;
                break;
            }
        }
    }
    if (identical) return { state, events: [] };
    // Prune heights/estimates/expansion for ids no longer present.
    const heights = pruneMap(state.heights, keep);
    const estimates = pruneMap(state.estimates, keep);
    const expansion = pruneMap(state.expansion, keep);
    return {
        state: {
            ...state,
            // Snapshot the payload: `ReadonlyArray` is a compile-time
            // contract, not a runtime guarantee. A caller could pass a
            // live array and later mutate it, which would silently change
            // `orderedIds` without rebuilding `idSet` / re-pruning the
            // maps. (codex P2 on #1236.)
            orderedIds: [...next],
            idSet: keep,
            heights,
            estimates,
            expansion,
        },
        events: removed > 0 ? [{ type: "ids-pruned", removed }] : [],
    };
}

function onExpansionResolved(state: AgentPaneLayoutState, command: Cmd<"ExpansionResolved">): ReducerResult {
    // Authoritative resolved value (currentExpansion already applied the
    // per-kind precedence) — just set it. No "pin wins" guard here.
    return resolveExpansions(state, [command]);
}

function onExpansionsResolved(state: AgentPaneLayoutState, command: Cmd<"ExpansionsResolved">): ReducerResult {
    return resolveExpansions(state, command.rows);
}

function onRowMeasured(state: AgentPaneLayoutState, command: Cmd<"RowMeasured">): ReducerResult {
    return measureRows(state, [command]);
}

function onRowsMeasured(state: AgentPaneLayoutState, command: Cmd<"RowsMeasured">): ReducerResult {
    return measureRows(state, command.rows);
}

function onEstimateSet(state: AgentPaneLayoutState, command: Cmd<"EstimateSet">): ReducerResult {
    return estimateRows(state, [command]);
}

function onEstimatesSet(state: AgentPaneLayoutState, command: Cmd<"EstimatesSet">): ReducerResult {
    return estimateRows(state, command.rows);
}

function onMeasurementInvalidated(state: AgentPaneLayoutState, command: Cmd<"MeasurementInvalidated">): ReducerResult {
    if (!state.heights.has(command.nodeId)) return { state, events: [] };
    const heights = new Map(state.heights);
    heights.delete(command.nodeId);
    return {
        state: { ...state, heights },
        events: [
            { type: "measurement-invalidated", nodeId: command.nodeId },
        ],
    };
}

function onScrolled(state: AgentPaneLayoutState, command: Cmd<"Scrolled">): ReducerResult {
    if (
        state.scrollTop === command.scrollTop &&
        state.viewportPx === command.viewportPx
    ) {
        return { state, events: [] };
    }
    return {
        state: {
            ...state,
            scrollTop: command.scrollTop,
            viewportPx: command.viewportPx,
        },
        events: [],
    };
}

function onScrollMarginChanged(state: AgentPaneLayoutState, command: Cmd<"ScrollMarginChanged">): ReducerResult {
    if (state.scrollMarginPx === command.px) return { state, events: [] };
    return { state: { ...state, scrollMarginPx: command.px }, events: [] };
}

function onZoomChanged(state: AgentPaneLayoutState, command: Cmd<"ZoomChanged">): ReducerResult {
    // INV-2: zoom never touches heights/positions. The single
    // ancestor CSS `zoom` re-scales the unzoomed layout at render.
    if (state.zoom === command.zoom) return { state, events: [] };
    return {
        state: { ...state, zoom: command.zoom },
        events: [{ type: "zoom-changed-no-relayout", zoom: command.zoom }],
    };
}

const HANDLERS: Handlers = {
    NodesChanged: onNodesChanged,
    ExpansionResolved: onExpansionResolved,
    ExpansionsResolved: onExpansionsResolved,
    RowMeasured: onRowMeasured,
    RowsMeasured: onRowsMeasured,
    EstimateSet: onEstimateSet,
    EstimatesSet: onEstimatesSet,
    MeasurementInvalidated: onMeasurementInvalidated,
    Scrolled: onScrolled,
    ScrollMarginChanged: onScrollMarginChanged,
    ZoomChanged: onZoomChanged,
};

export function update(
    state: AgentPaneLayoutState,
    command: AgentPaneLayoutCommand,
): ReducerResult {
    const handle = pickHandler("agent-pane-layout", HANDLERS, command.type) as
        | ((state: AgentPaneLayoutState, command: AgentPaneLayoutCommand) => ReducerResult)
        | undefined;
    if (!handle) return { state, events: [] };
    return handle(state, command);
}

/** Immutable filter of a Map down to the `keep` key set. Returns the SAME
 *  reference when nothing is removed (preserves no-op short-circuiting). */
function pruneMap<V>(
    map: ReadonlyMap<string, V>,
    keep: ReadonlySet<string>,
): ReadonlyMap<string, V> {
    let anyRemoved = false;
    for (const k of map.keys()) {
        if (!keep.has(k)) {
            anyRemoved = true;
            break;
        }
    }
    if (!anyRemoved) return map;
    const next = new Map<string, V>();
    for (const [k, v] of map) if (keep.has(k)) next.set(k, v);
    return next;
}

// ── Selectors (pure projections — the renderer reads these) ──────────

/** In-flow CSS-px height of a row in its current state: measured, else
 *  estimate, else default. */
export function effectiveHeight(
    state: AgentPaneLayoutState,
    nodeId: string,
): number {
    return layoutHeightFor(state, nodeId, inFlowState(state.expansion.get(nodeId)));
}

export interface RowPosition {
    nodeId: string;
    index: number;
    /** Unzoomed CSS px from the scroll-container top, includes scrollMargin. */
    start: number;
    height: number;
    /** === start + height; the next row starts ROW_GAP_PX later (INV-1). */
    end: number;
}

/** Prefix-sum positions over the full virtualized region. O(n).
 *  start[i+1] === end[i] + ROW_GAP_PX by construction → slots never overlap
 *  and are spaced exactly like streaming-buffer rows (INV-1). */
export function positions(state: AgentPaneLayoutState): RowPosition[] {
    const out: RowPosition[] = new Array(state.orderedIds.length);
    let cursor = state.scrollMarginPx;
    for (let i = 0; i < state.orderedIds.length; i++) {
        const nodeId = state.orderedIds[i];
        const height = effectiveHeight(state, nodeId);
        const start = cursor;
        const end = start + height;
        out[i] = { nodeId, index: i, start, height, end };
        cursor = end + ROW_GAP_PX;
    }
    return out;
}

/** Total scrollable height of the virtualized region (excludes scrollMargin,
 *  which is contributed by the header element above it): every row plus the
 *  gap after it. The trailing gap separates the last head row from the
 *  streaming buffer's first row exactly as buffer rows are separated. */
export function totalSize(state: AgentPaneLayoutState): number {
    let sum = 0;
    for (const id of state.orderedIds) sum += effectiveHeight(state, id) + ROW_GAP_PX;
    return sum;
}

/** Inclusive visible-row index range, padded by overscan. An empty region
 *  returns `{ startIndex: 0, endIndex: -1 }` (start > end ⇒ render nothing). */
export interface WindowRange {
    startIndex: number;
    endIndex: number;
}

/** Window over an ALREADY-COMPUTED positions array — lets the store share
 *  one prefix-sum pass across rows/totalSize/window (O(n), not O(3n)). */
export function windowRangeOf(
    pos: ReadonlyArray<RowPosition>,
    scrollTop: number,
    viewportPx: number,
    overscan: number,
    overscanPx = 0,
): WindowRange {
    if (pos.length === 0) return { startIndex: 0, endIndex: -1 };

    // A scroll position past the last row (the content shrank under it: a re-measure, a removal) shows the
    // last screenful, as the browser does once it clamps the position: never an empty window over rows.
    const contentEnd = pos[pos.length - 1].end;
    const top = scrollTop >= contentEnd ? Math.max(0, contentEnd - Math.max(viewportPx, 1)) : scrollTop;
    const bottom = top + viewportPx;

    // First row whose `end > top` (lowest index still visible at the top edge).
    const first = firstEndingAfter(pos, top);
    if (first === pos.length) return { startIndex: 0, endIndex: -1 };

    // Last row whose `start < bottom` (highest index still visible).
    const last = lastStartingBefore(pos, bottom);
    if (last < first) return { startIndex: 0, endIndex: -1 };

    // The wider of the row overscan and the pixel overscan, each side.
    const startByPx = overscanPx > 0 ? firstEndingAfter(pos, top - overscanPx) : first;
    const endByPx = overscanPx > 0 ? lastStartingBefore(pos, bottom + overscanPx) : last;
    return {
        startIndex: Math.max(0, Math.min(first - overscan, startByPx)),
        endIndex: Math.min(pos.length - 1, Math.max(last + overscan, endByPx)),
    };
}

/** The lowest index whose row ends below `y` (`pos.length` when none does). */
function firstEndingAfter(pos: ReadonlyArray<RowPosition>, y: number): number {
    let lo = 0;
    let hi = pos.length - 1;
    let found = pos.length;
    while (lo <= hi) {
        const mid = (lo + hi) >> 1;
        if (pos[mid].end > y) {
            found = mid;
            hi = mid - 1;
        } else {
            lo = mid + 1;
        }
    }
    return found;
}

/** The highest index whose row starts above `y` (`-1` when none does). */
function lastStartingBefore(pos: ReadonlyArray<RowPosition>, y: number): number {
    let lo = 0;
    let hi = pos.length - 1;
    let found = -1;
    while (lo <= hi) {
        const mid = (lo + hi) >> 1;
        if (pos[mid].start < y) {
            found = mid;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    return found;
}

export function windowRange(state: AgentPaneLayoutState): WindowRange {
    return windowRangeOf(
        positions(state),
        state.scrollTop,
        state.viewportPx,
        state.overscan,
        state.overscanPx,
    );
}

/** The render-ready layout view. Computes the prefix-sum ONCE and derives
 *  totalSize + window from it — the single O(n) pass the store projects. */
export interface LayoutView {
    rows: RowPosition[];
    totalSize: number;
    window: WindowRange;
    /** The scroll margin `rows[].start` includes (the virtualized region's
     *  offset in the scroll container). Subtract this — not a live
     *  `offsetTop` read — to place a row inside the region: it is the exact
     *  value the positions were computed from, and reading it forces no
     *  layout. */
    scrollMarginPx: number;
}

export function computeLayoutView(state: AgentPaneLayoutState): LayoutView {
    const rows = positions(state);
    const total = rows.length === 0
        ? 0
        : rows[rows.length - 1].end + ROW_GAP_PX - state.scrollMarginPx;
    const window = windowRangeOf(
        rows,
        state.scrollTop,
        state.viewportPx,
        state.overscan,
        state.overscanPx,
    );
    return { rows, totalSize: total, window, scrollMarginPx: state.scrollMarginPx };
}
