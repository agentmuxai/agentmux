// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// DroneViewModel — owns the per-pane state for the Drone widget.
//
// Phase 1.5 PR 4 (lineage spec retired in #1928) routes per-run
// state through the `drone-run-state` slice
// (#10) — same lifecycle pattern as slice #9 (browser-pane-state).
//
// What's reducer-backed (slot store, `recordDispatch` audit ring):
//   - activeRunId, status, blockResults, run output, run error
//
// What stays as view-model state (pure UI editing, no event-folded):
//   - draft graph, selection, running button-flag, runs list, errors

import { registerRecycleBlocker } from "@/app/store/recycle-blockers";
import { registerUnsavedHolder } from "@/app/view/editor/editor-unsaved";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { BlockNodeModel } from "@/app/block/blocktypes";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { sectionKeyOf, sectionOf } from "@/app/store/pane-sections";
import { DRONE_SECTIONS, type DroneSection } from "./drone-sections";
import {
    dispatch as dispatchDroneRun,
    registerPane,
    unregisterPane,
    type AgentBlockResult,
    type BlockRunStatus,
} from "@/app/store/drone-run-state-store";
import { t } from "@/app/i18n/i18n";
import { scaledMs, shouldReduceMotion } from "@/app/motion/motion";
import { onMuxEvent } from "@/app/store/mps";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { WpsEvent } from "@/app/store/mps-events";
import type { DroneCardInfo } from "@/types/rpc/DroneCardInfo";
import type { DroneTrigger } from "@/types/rpc/DroneTrigger";
import { UNSAVED_TRIGGER_PREFIX } from "./drone-trigger-kind";
import type { JobsActResult } from "@/types/rpc/JobsActResult";
import type { PayloadSchemaResp } from "@/types/rpc/PayloadSchemaResp";
import type { RunEvent } from "@/types/rpc/RunEvent";
import { getMuxObjectAtom, makeORef } from "@/app/store/mos";
import { batch, createMemo, createSignal, type Accessor } from "solid-js";
import { createStore, produce, reconcile, type SetStoreFunction } from "solid-js/store";

import { blockMeta } from "./block-registry";
import { layoutGraphInWorker } from "./drone-layout-runner";
import type { LayoutPoint, LayoutTile } from "./drone-layout";
import {
    defaultViewport,
    emptyGraph,
    type BlockKind,
    type FlowEdge,
    type FlowNode,
    type DroneDefinition,
    type DroneGraph,
    type DroneRun,
    type DroneViewport,
} from "./drone-types";

/** How the canvas gets node positions: derived by the layout engine each time (auto), or the stored ones the person placed (manual). */
export type DroneLayoutMode = "auto" | "manual";

/**
 * The mode a freshly opened graph starts in. A graph with no positions of its own (a blank
 * drone, or one an agent wrote position-less) opens in Auto, where the engine derives them;
 * a graph carrying stored positions opens in Manual exactly as its author left it, with
 * "Arrange to fit" one click away — nothing hand-placed is ever silently reshuffled.
 */
export function defaultLayoutMode(nodes: readonly { position: LayoutPoint }[]): DroneLayoutMode {
    return nodes.every((n) => n.position.x === 0 && n.position.y === 0) ? "auto" : "manual";
}

/** How long a re-flow glides tiles to their new positions (live reflow, report §6: about 150 ms). */
export const LAYOUT_ANIM_MS = 150;

/** Every position in `to` moved from `from` by fraction `t` (ids `from` lacks snap straight to `to`). */
export function interpolatePositions(
    from: Record<string, LayoutPoint>,
    to: Record<string, LayoutPoint>,
    t: number,
): Record<string, LayoutPoint> {
    const out: Record<string, LayoutPoint> = {};
    for (const [id, p] of Object.entries(to)) {
        const f = from[id];
        out[id] = f ? { x: f.x + (p.x - f.x) * t, y: f.y + (p.y - f.y) * t } : p;
    }
    return out;
}

/** The position a node is drawn at: its derived one in Auto (when the engine has answered for it), else the stored one. */
export function displayedPosition(
    mode: DroneLayoutMode,
    derived: Record<string, LayoutPoint> | null,
    node: { id: string; position: LayoutPoint }
): LayoutPoint {
    return mode === "auto" ? (derived?.[node.id] ?? node.position) : node.position;
}

const BLANK_DRONE = (): DroneDefinition => ({
    id: "",
    name: "Untitled Drone",
    description: "",
    graph: emptyGraph(),
    viewport: defaultViewport(),
    created_at: 0,
    updated_at: 0,
});

/** What the model asks of an open trigger editor. */
export interface OpenTriggerForm {
    /** Whether something was typed that is not in the draft. */
    edited(): boolean;
    /** Put it in the draft; false when the form shows errors instead. */
    commit(): boolean;
}

/** A pane's draft lives only in the page, so the idle reload waits for one with unsaved edits. */
const live = new Set<{ hasUnsavedEdits(): boolean }>();
registerRecycleBlocker(() => ([...live].some((m) => m.hasUnsavedEdits()) ? "a drone has unsaved changes" : null));

export class DroneViewModel {
    viewType = "drone";
    blockId: string;

    viewName: Accessor<string>;
    /** The pane's zoom (`term:zoom`): its bar, controls and run panel, not the graph. */
    zoom: Accessor<number>;

    /** The block's meta — the host context's, reactive. */
    meta: Accessor<MetaType | undefined>;
    /** Whether the pane is on screen (its tab active, its window shown). */
    shown: Accessor<boolean>;
    private setMeta: (patch: Record<string, unknown>) => void;
    /** The selected section: Drones (default) or Runs. */
    sectionAtom: Accessor<DroneSection>;
    selectSection = (section: DroneSection): void => {
        this.setMeta({ [sectionKeyOf("drone")]: section });
    };
    /** How many jobs are failing: shown in the title while on Jobs. Set by the Jobs view. */
    private _jobsFailing = createSignal(0);
    jobsFailing: Accessor<number> = this._jobsFailing[0];
    setJobsFailing = (n: number): void => {
        this._jobsFailing[1](n);
    };
    /** One-shot job to open in the Jobs view (`drone:job`), or null. */
    jobRequest = (): string | null => {
        const id = this.meta()?.["drone:job"];
        return typeof id === "string" && id ? id : null;
    };
    clearJobRequest = (): void => {
        if (this.meta()?.["drone:job"] != null) this.setMeta({ "drone:job": null });
    };

    // --- list of saved drones
    private _list = createSignal<DroneDefinition[]>([]);
    listAtom: Accessor<DroneDefinition[]> = this._list[0];
    setList = this._list[1];

    // --- what the pane shows: the cards (My drones and the templates) or a drone's canvas. A pane always opens on the
    // cards; opening a drone or starting a new one goes to the canvas, "back to drones" returns.
    private _screen = createSignal<"cards" | "canvas">("cards");
    screenAtom: Accessor<"cards" | "canvas"> = this._screen[0];
    showCards = (): void => {
        this.leaveDraft(() => {
            this._screen[1]("cards");
            void this.refreshCards();
        });
    };
    showCanvas = (): void => {
        this._screen[1]("canvas");
    };

    // --- what each card of "My drones" says beyond the drone itself: who made it, whether it is on, how its last run went
    private _cards = createSignal<Record<string, DroneCardInfo>>({});
    cardsAtom: Accessor<Record<string, DroneCardInfo>> = this._cards[0];

    // --- the drone currently open in the canvas (a draft until saved)
    //
    // Backed by a Solid STORE, not a signal. A signal holding the whole
    // DroneDefinition replaces the object on every edit, so any reader
    // of `graph.nodes` re-runs — fatal for smooth node dragging at 50+
    // nodes. A store proxies each node/field independently, so moving
    // one node touches only that node's `position` binding. See
    // SPEC_DRONE_CANVAS_NODE_EDITOR_2026_06_05.md §8.
    private _draftStore = createStore<DroneDefinition>(BLANK_DRONE());
    private draft: DroneDefinition = this._draftStore[0];
    private setDraftStore: SetStoreFunction<DroneDefinition> = this._draftStore[1];

    // Stable accessor — the rest of the codebase keeps calling
    // `m.draftAtom()`. Returns the live store proxy; property reads on
    // it (`.graph.nodes`) stay fine-grained inside a tracking scope.
    draftAtom: Accessor<DroneDefinition> = () => this.draft;

    // --- draft identity: bumped whenever the whole draft is replaced (open / new / save / reload),
    // so view state tied to one draft (an open trigger editor) knows it must not outlive it.
    private _draftGeneration = createSignal(0);
    draftGenerationAtom: Accessor<number> = this._draftGeneration[0];

    /** Replace the entire draft (load / new / post-save normalize).
     *  Uses `reconcile` (keyed on node/edge `id`) so surviving DOM nodes
     *  and edges are diffed in place rather than torn down + rebuilt. */
    private setDraft(next: DroneDefinition): void {
        this._draftGeneration[1]((n) => n + 1);
        this.kept = droneContent(next);
        this.setDraftStore(reconcile(next));
    }

    // --- which node is selected in the canvas (drives inline NodeFields)
    private _selected = createSignal<string | null>(null);
    selectedAtom: Accessor<string | null> = this._selected[0];
    setSelected = this._selected[1];

    // --- canvas viewport (pan + zoom). Deliberately SEPARATE from the
    // draft store: panning/zooming updates only this one transform, so
    // it never re-runs a node binding. Synced into draft.viewport at
    // save time (so it persists). See spec §8.2.
    private _viewport = createSignal<DroneViewport>(defaultViewport());
    viewportAtom: Accessor<DroneViewport> = this._viewport[0];
    setViewport = (patch: Partial<DroneViewport>): void => {
        this._viewport[1]((v) => ({ ...v, ...patch }));
    };

    // Bumped by the view's own pan/zoom handlers (never by a programmatic setViewport):
    // lets a glide's anchor tracking tell the person's camera move from a refit the
    // layout effects themselves applied, which must not end the tracking.
    private _viewportGesture = createSignal(0);
    viewportGestureAtom: Accessor<number> = this._viewportGesture[0];
    noteViewportGesture = (): void => {
        this._viewportGesture[1]((n) => n + 1);
    };

    // --- canvas pixel size, kept current by the Canvas via a
    // ResizeObserver. Used to place a node at the visible center when a
    // top-bar chip is clicked (the no-drag fallback).
    private _canvasSize = createSignal<{ w: number; h: number }>({ w: 0, h: 0 });
    canvasSizeAtom: Accessor<{ w: number; h: number }> = this._canvasSize[0];
    setCanvasSize = (size: { w: number; h: number }): void => {
        this._canvasSize[1](size);
    };

    // --- Auto/Manual layout (the wrapping-layout order, PR3): in Auto the canvas draws
    // positions derived by the layout engine (drone-layout-runner) instead of the stored
    // ones. Derived positions are view state only — never written into the draft, so a
    // resize or zoom re-flow cannot churn the saved graph's content hash. "Tidy up" bakes
    // them into the draft and switches to Manual, like n8n's tidy; and switching to Manual
    // on a graph that opened in Auto bakes too, so the toggle cannot pile every tile at
    // the origin (see setLayoutMode).
    private _layoutMode = createSignal<DroneLayoutMode>("auto");
    layoutModeAtom: Accessor<DroneLayoutMode> = this._layoutMode[0];
    private _derivedPositions = createSignal<Record<string, LayoutPoint> | null>(null);
    derivedPositionsAtom: Accessor<Record<string, LayoutPoint> | null> = this._derivedPositions[0];
    // The landed layout's edge bend points, sharing the derived positions' lifetime: the
    // canvas draws settled Auto edges through them (a row-turn edge runs in the gutter
    // between rows). Cleared with the positions so a stale routing never outlives them.
    private _derivedBends = createSignal<Record<string, LayoutPoint[]> | null>(null);
    derivedBendsAtom: Accessor<Record<string, LayoutPoint[]> | null> = this._derivedBends[0];
    // While a re-flow glides, the positions actually drawn: they move from the previous layout
    // to the derived one over LAYOUT_ANIM_MS, so tiles (and the edges attached to them, which
    // read the same positions) travel together. Null when settled; displayPos prefers them.
    private _animatedPositions = createSignal<Record<string, LayoutPoint> | null>(null);
    animatedPositionsAtom: Accessor<Record<string, LayoutPoint> | null> = this._animatedPositions[0];
    private animRaf: number | null = null;
    private animFrom: Record<string, LayoutPoint> | null = null;
    private animTo: Record<string, LayoutPoint> | null = null;
    private animStart = 0;
    private animDuration = LAYOUT_ANIM_MS;
    // Bumped whenever a graph opens and its derived positions are cleared. Two position-less
    // graphs can share node/edge ids and topology (the same template, or one drone opened
    // again), so the canvas's layout cache key and fit-once key fold this in to treat a new
    // opening like a new structure.
    private _layoutOpening = createSignal(0);
    layoutOpeningAtom: Accessor<number> = this._layoutOpening[0];
    private layoutRequestSeq = 0;
    // Whether this session's stored positions are not a layout of their own: set when a
    // graph opens in Auto (it stores none), cleared by any bake (which makes the stored
    // positions the layout) or when a graph opens in Manual. Gates the bake on the
    // Auto -> Manual switch. Session state, because stored positions change under it
    // (a node added in Auto carries a drop position) without changing what Manual falls
    // back to — re-deriving it from the nodes would lose exactly that case.
    private _openedInAuto = false;

    setLayoutMode = (mode: DroneLayoutMode): void => {
        if (
            mode === "manual" &&
            this._layoutMode[0]() === "auto" &&
            this._derivedPositions[0]() &&
            this._openedInAuto
        ) {
            // A graph that opened in Auto has no stored layout of its own to fall back
            // to, so Manual without a bake would redraw its tiles stacked at the origin
            // and lose the layout on screen. Bake the derived positions first. A graph
            // that opened in Manual is left untouched: Manual restores its stored layout.
            this.bakeDerivedPositions();
        }
        this._layoutMode[1](mode);
        if (mode === "manual") {
            // Bump the sequence so a layout still in flight cannot write stale derived
            // positions back while Manual (they would greet the next Auto, Tidy-ready).
            this.layoutRequestSeq += 1;
            this._derivedPositions[1](null);
            this._derivedBends[1](null);
            this.cancelLayoutAnimation();
        }
    };

    /** Forget the derived positions (a different drone was opened): the next Auto request starts clean. */
    private clearDerivedPositions(): void {
        this.layoutRequestSeq += 1;
        this._derivedPositions[1](null);
        this._derivedBends[1](null);
        this.cancelLayoutAnimation();
        this._layoutOpening[1]((n) => n + 1);
    }

    /**
     * Stop a re-flow glide where it stands — a drag, a mode switch, a new opening: tiles draw
     * at their derived positions from here (the glide's targets), never stranded mid-way.
     */
    cancelLayoutAnimation = (): void => {
        this.stopGlide();
        this._animatedPositions[1](null);
    };

    /** Tear the glide's frame loop down without clearing the drawn positions (a superseding glide replaces them in the same breath). */
    private stopGlide(): void {
        if (this.animRaf !== null) cancelAnimationFrame(this.animRaf);
        this.animRaf = null;
        this.animFrom = null;
        this.animTo = null;
    }

    /** Glide the drawn positions from `prev` (wherever the tiles are now) to a fresh layout, frame by frame. */
    private glideTo(to: Record<string, LayoutPoint>, prev: Record<string, LayoutPoint> | null): void {
        // The motion policy decides: a reduced transition (or Animations off, scale 0) snaps.
        const duration = shouldReduceMotion("transition") ? 0 : scaledMs(LAYOUT_ANIM_MS);
        const ids = Object.keys(to);
        // A changed node set is a new structure, not a re-flow: it snaps (the fit effect frames it).
        const glides =
            prev !== null &&
            duration > 0 &&
            ids.length === Object.keys(prev).length &&
            ids.every((id) => id in prev) &&
            ids.some((id) => prev[id].x !== to[id].x || prev[id].y !== to[id].y);
        this.stopGlide();
        if (!glides || !prev) {
            this._animatedPositions[1](null);
            return;
        }
        this.animFrom = prev;
        this.animTo = to;
        this.animDuration = duration;
        this.animStart = performance.now();
        this._animatedPositions[1](interpolatePositions(prev, to, 0));
        const step = () => {
            if (!this.animFrom || !this.animTo) return;
            const t = Math.min(1, (performance.now() - this.animStart) / this.animDuration);
            const eased = 1 - Math.pow(1 - t, 3);
            this._animatedPositions[1](interpolatePositions(this.animFrom, this.animTo, eased));
            if (t < 1) this.animRaf = requestAnimationFrame(step);
            else this.cancelLayoutAnimation();
        };
        this.animRaf = requestAnimationFrame(step);
    }

    /**
     * Ask the layout worker for derived positions for the current draft at this wrap width
     * (pane width / zoom, in flow units). Only the newest request applies; a null answer
     * (worker failed or superseded) leaves the previous derived positions — and any node
     * they do not cover — on their stored positions.
     */
    requestAutoLayout(wrapWidth: number, tile: LayoutTile): void {
        const graph = this.draftAtom().graph;
        if (graph.nodes.length === 0 || wrapWidth <= 0) return;
        const seq = ++this.layoutRequestSeq;
        void layoutGraphInWorker(
            {
                nodes: graph.nodes.map((n) => ({ id: n.id })),
                edges: graph.edges.map((e) => ({ id: e.id, source: e.source, target: e.target })),
                tile,
                wrapWidth,
            },
            this.blockId
        ).then((result) => {
            if (seq !== this.layoutRequestSeq || !result) return;
            // Where the tiles are drawn now (mid-glide if one is running), so a newer re-flow glides on from there.
            const prev = this._animatedPositions[0]() ?? this._derivedPositions[0]();
            // Glide first, publish derived second: the canvas's landing effect reads the animated
            // positions to tell a glide from a snap, and effects flush between the two sets.
            // Bends publish with the positions, just before them, for the same reason: the
            // landing effect frames the drawn box, bends included.
            this.glideTo(result.positions, prev);
            this._derivedBends[1](result.bends);
            this._derivedPositions[1](result.positions);
        });
    }

    /** Write the derived positions into the draft as stored ones (nodes the engine has not placed keep theirs). */
    private bakeDerivedPositions(): void {
        const derived = this._derivedPositions[0]();
        if (!derived) return;
        this.setDraftStore(
            produce((d) => {
                for (const n of d.graph.nodes) {
                    const p = derived[n.id];
                    if (p) n.position = { x: p.x, y: p.y };
                }
            })
        );
        // The stored positions are the layout now; Manual can fall back to them.
        this._openedInAuto = false;
    }

    /** Bake the derived positions into the draft as stored ones and switch to Manual (n8n's "Tidy up"). */
    tidyUpLayout(): void {
        if (!this._derivedPositions[0]()) return;
        this.bakeDerivedPositions();
        this.setLayoutMode("manual");
    }

    // Node footprint is one fixed tile size (see TILE_W in drone-canvas-helpers.ts): layout never
    // measures a node, and selecting a node opens its editor as an overlay that leaves
    // the tile — and so every wire and neighbour — where it was.

    // --- which EDGE is selected (for delete). Mutually exclusive with
    // node selection.
    private _selectedEdge = createSignal<string | null>(null);
    selectedEdgeAtom: Accessor<string | null> = this._selectedEdge[0];
    setSelectedEdge = (id: string | null): void => {
        this._selectedEdge[1](id);
        if (id) this._selected[1](null);
    };

    // --- run state
    //
    // `_running` is the in-flight `await RunDroneCommand` flag — bound
    // to the NodeTypeBar's Run button disable. It's a UI thing, separate from the
    // slot's `status` (which is "idle"|"running"|"done"|"failed", folded
    // from `dronerun:<id>` events). Keeping it in the view.
    private _running = createSignal<boolean>(false);
    runningAtom: Accessor<boolean> = this._running[0];
    setRunning = this._running[1];

    // ── Slot-projected cells (reducer-backed via slice #10) ────────
    //
    // These signals are written ONLY by the slot's projector. The
    // view dispatches `RunStarted` / `BlockDone` / etc. and the slot
    // calls back into the projector setters below to keep these in
    // sync. Reads stay through the accessors so the rest of the
    // codebase doesn't notice the migration.
    private _activeRunId = createSignal<string | null>(null);
    activeRunIdAtom: Accessor<string | null> = this._activeRunId[0];

    /** Mark a run as the open one (from the Runs section), so the builder's run panel shows it active. */
    selectActiveRun = (runId: string | null): void => {
        this._activeRunId[1](runId);
    };

    private _blockResults = createSignal<Record<string, AgentBlockResult>>({});
    blockResultsAtom: Accessor<Record<string, AgentBlockResult>> = this._blockResults[0];

    blockResultAtom(blockId: string): AgentBlockResult | undefined {
        return this.blockResultsAtom()[blockId];
    }

    private _blockStatus = createSignal<Record<string, BlockRunStatus>>({});
    /** Per-block live status for the canvas nodes; empty when no run has touched this drone. */
    blockStatusAtom: Accessor<Record<string, BlockRunStatus>> = this._blockStatus[0];

    private _loopIterations = createSignal<Record<string, number>>({});
    /** The pass each loop block is on, by block id; absent means the first pass. */
    loopIterationsAtom: Accessor<Record<string, number>> = this._loopIterations[0];

    // ── Non-reducer-backed view-only cells ─────────────────────────
    private _runs = createSignal<DroneRun[]>([]);
    runsAtom: Accessor<DroneRun[]> = this._runs[0];
    setRuns = this._runs[1];

    /** What the open drone can read of what starts it; null until srv has answered. */
    private _payloadSchema = createSignal<PayloadSchemaResp | null>(null);
    payloadSchemaAtom: Accessor<PayloadSchemaResp | null> = this._payloadSchema[0];
    setPayloadSchema = this._payloadSchema[1];
    private payloadSchemaAsk = 0;

    private _error = createSignal<string | null>(null);
    errorAtom: Accessor<string | null> = this._error[0];
    setError = this._error[1];

    // The drone on the canvas as it was when loaded or last saved here: what the person's own edits are measured against.
    // It is the content alone, from the same read that supplied it, so a save landing between two reads cannot pair old
    // content with a newer revision. An agent saves through the Drone tool, so the stored drone can move while it is open.
    private base: { content: string } | null = null;
    // The draft as it was last loaded, started or saved here: what "unsaved edits" is measured against. Unlike `base` a new
    // drone has one too.
    // Signals, as is the open form below: whoever says the drone is unsaved (the window's record) hears of each change.
    private _kept = createSignal(droneContent(BLANK_DRONE()));
    private get kept(): string {
        return this._kept[0]();
    }
    private set kept(content: string) {
        this._kept[1](content);
    }
    private pendingLeave: ((leave: boolean) => void) | null = null;
    private _leaving = createSignal(false);
    /** True while the pane asks what to do with unsaved edits before it leaves the draft. */
    leavingAtom: Accessor<boolean> = this._leaving[0];
    private saving = false;
    private _changed = createSignal<DroneChangedNotice | null>(null);
    /** Set when the open drone was saved by someone else: reloaded for a clean pane, a choice for one with unsaved edits. */
    changedAtom: Accessor<DroneChangedNotice | null> = this._changed[0];

    // Active `dronerun:<id>` subscription. Stored so we can
    // unsubscribe on dispose / when the run changes.
    private activeRunUnsub: (() => void) | null = null;

    // `drones:changed`: a drone was saved, deleted or defined elsewhere (another window, an agent),
    // so the list this pane shows is read again.
    private dronesChangedUnsub: (() => void) | null = null;
    private reconnectUnsub: (() => void) | null = null;

    // Idempotency flag — block-cleanup paths can call dispose() more
    // than once on the same view model. A second call would re-fire
    // `dispatchDroneRun(..., Disposed)` against a slot the first
    // call already removed, throwing "unregistered pane" out of
    // teardown. Codex P2 on PR #844.
    private disposed = false;
    private stopHolding: () => void = () => {};

    // A native pane tab (Pane Tab contract Phase 2c): built by `create(ctx)`
    // (drone.tsx); its own block's meta comes from the host context.
    constructor(ctx: PaneTabHostContext) {
        live.add(this);
        this.blockId = ctx.blockId;
        this.meta = ctx.meta;
        this.setMeta = (patch) => {
            if (ctx.setMeta) void ctx.setMeta(patch);
        };
        this.zoom = createMemo(() => paneZoom(this.blockId, this.meta()));
        this.shown = createMemo(() => (ctx.visibility?.() ?? "active") === "active");
        this.sectionAtom = createMemo<DroneSection>(() => sectionOf(DRONE_SECTIONS, "drone", this.meta() as Record<string, unknown> | undefined));
        this.viewName = createMemo(() => {
            if (this.sectionAtom() === "runs") {
                const failing = this.jobsFailing();
                return failing > 0
                    ? t("wardenTitle.failing", { name: t("drone.section.runs"), n: String(failing) })
                    : t("drone.section.runs");
            }
            // On Drones: the cards read Drones; a drone open on the builder reads its name, as today.
            if (this.screenAtom() === "cards") return t("drone.section.drones");
            return (this.meta()?.["frame:title"] as string) ?? this.draftAtom().name;
        });

        // Register the slot SYNCHRONOUSLY so the first dispatch (in
        // `run()`) never races against a missing pane.
        registerPane(this.blockId, {
            closed: () => {
                // Closed-flag transitions are handled via `dispose()`'s
                // unregisterPane — no view-model signal to mirror.
            },
            runId: (next) => this._activeRunId[1](next === "" ? null : next),
            droneId: () => {
                // Not mirrored — the view reads draft.id, not the slot's
                // droneId. Keeping the projection a no-op so the slot
                // surface stays uniform with slice #9.
            },
            status: () => {
                // Not mirrored — nothing reads a drone-level status signal
                // today (the runs-list row carries it). Keeping the
                // projection a no-op so the slot surface stays uniform.
            },
            blockResults: (next) => this._blockResults[1](next),
            blockStatus: (next) => this._blockStatus[1](next),
            loopIterations: (next) => this._loopIterations[1](next),
            output: () => {
                // The terminal `output` projection is unused today — the
                // Run panel reads the runs-list row instead, and the
                // inspector reads blockResults. Reserved for Phase 2
                // when a drone-level result panel lands.
            },
            error: () => {
                // Same rationale as `output` — terminal error surfaces
                // via the runs-list row. Reserved for Phase 2.
            },
        });

        void this.refreshList();
        void this.refreshCards();
        const catchUp = () => {
            void this.refreshList();
            void this.refreshCards();
            void this.checkOpenDrone();
        };
        this.dronesChangedUnsub = onMuxEvent(WpsEvent.DronesChanged, catchUp);
        // An event sent while the connection was down is not sent again.
        this.reconnectUnsub = onReconnectRefresh(catchUp);
        // Asked about before the pane goes, like an Editor's unsaved text.
        this.stopHolding = registerUnsavedHolder(this.blockId, () => (this.hasUnsavedEdits() ? t("unsaved.drone") : null));
    }

    /** Read again who made each drone, whether it is on and how its last run went. A failure leaves the cards as they were. */
    async refreshCards(): Promise<void> {
        try {
            const rows = await RpcApi.ListDroneCardsCommand(TabRpcClient);
            this._cards[1](Object.fromEntries(rows.map((row) => [row.id, row])));
        } catch {
            // The cards still show each drone's name and description without it.
        }
    }

    async refreshList(): Promise<void> {
        try {
            const list = await RpcApi.ListDronesCommand(TabRpcClient, {});
            this.setList(list);
            this.setError(null);
        } catch (e) {
            this.setError(`Failed to load drones: ${(e as Error).message ?? e}`);
        }
    }

    /** Remember what the open drone is now, as srv has it, so a later change by someone else can be told from the person's own edits. */
    private markBase(stored: DroneDefinition): void {
        // Content and its base come from this one definition read; srv's revision is not read separately for the base.
        this.base = this.draftAtom().id === stored.id ? { content: droneContent(stored) } : null;
    }

    /** The open trigger form, whose typing is not in the draft until it is committed. */
    private _openForm = createSignal<OpenTriggerForm | null>(null);
    private get openForm(): OpenTriggerForm | null {
        return this._openForm[0]();
    }
    private set openForm(form: OpenTriggerForm | null) {
        this._openForm[1](() => form);
    }

    /** The open trigger form says what it holds; the answer undoes it when the form closes. */
    watchTriggerForm(form: OpenTriggerForm): () => void {
        this.openForm = form;
        return () => {
            if (this.openForm === form) this.openForm = null;
        };
    }

    private unsaved(): boolean {
        return droneContent(this.draftAtom()) !== this.kept || !!this.openForm?.edited();
    }

    /** Would a reload of the page lose something typed here? */
    hasUnsavedEdits(): boolean {
        return this.unsaved();
    }

    /** Puts back what "Discard changes" let go of, for a drone that then could not be opened in the draft's place. */
    private undoDiscard: (() => void) | null = null;

    /** True at once when the draft holds nothing unsaved; else what the person answers to the panel that asks. */
    private mayLeave(): true | Promise<boolean> {
        if (!this.unsaved()) return true;
        this.pendingLeave?.(false);
        this.selectSection("drones");
        this.showCanvas();
        this._leaving[1](true);
        return new Promise((resolve) => (this.pendingLeave = resolve));
    }

    private leaveDraft(go: () => void): void {
        const may = this.mayLeave();
        if (may === true) go();
        else void may.then((leave) => leave && go());
    }

    /** The person's answer: save the edits and go (staying if the save fails), drop them and go, or stay. */
    async answerLeave(choice: "save" | "discard" | "stay"): Promise<void> {
        const done = this.pendingLeave;
        if (!done) return;
        this.pendingLeave = null;
        this._leaving[1](false);
        if (choice === "discard") {
            const [kept, form] = [this.kept, this.openForm];
            this.undoDiscard = () => {
                this.kept = kept;
                this.openForm = form;
            };
            this.kept = droneContent(this.draftAtom());
            this.openForm = null;
        }
        done(choice === "save" ? (await this.save()) != null : choice === "discard");
    }

    /** The open drone was saved by someone else? A clean pane shows theirs; one with unsaved edits asks. Nothing typed is lost unasked. */
    private async checkOpenDrone(): Promise<void> {
        const id = this.draftAtom().id;
        const base = this.base;
        if (!id || !base || this.saving || this.disposed) return;
        try {
            const stored = await RpcApi.GetDroneCommand(TabRpcClient, { id });
            // A save of ours began, or another drone was opened, while this was asked.
            if (!stored || this.saving || this.base !== base || this.draftAtom().id !== id) return;
            // One definition read: unchanged content means no newer save to report.
            if (droneContent(stored) === base.content) return;
            const st = await RpcApi.GetDroneStateCommand(TabRpcClient, { id });
            if (this.saving || this.base !== base || this.draftAtom().id !== id) return;
            const by = savedByName(st.saved_by);
            if (droneContent(this.draftAtom()) === base.content && !this.openForm?.edited()) {
                this.setDraft(stored);
                this.base = { content: droneContent(stored) };
                this._changed[1]({ by, reloaded: true, stored });
            } else {
                this._changed[1]({ by, reloaded: false, stored });
            }
        } catch {
            // The drone may be gone, or srv busy: the canvas stays as it is.
        }
    }

    /** Take their version in place of the unsaved edits. */
    reloadChanged(): void {
        const c = this._changed[0]();
        if (!c) return;
        this.setDraft(c.stored);
        this.base = { content: droneContent(c.stored) };
        this._changed[1](null);
    }

    /** Keep the unsaved edits: the next save overwrites theirs, knowingly. */
    keepMine(): void {
        const c = this._changed[0]();
        if (!c) return;
        // The next save says it was made over theirs.
        this.setDraftStore("updated_at", c.stored.updated_at);
        this.base = { content: droneContent(c.stored) };
        this._changed[1](null);
    }

    dismissChanged(): void {
        this._changed[1](null);
    }

    /** Load a drone into the canvas as the draft. False when it was not opened. */
    async openDrone(id: string): Promise<boolean> {
        // The drone asked for is the one on the canvas with its edits: show it, rather than read over them.
        if (id === this.draftAtom().id && this.unsaved()) {
            void this.answerLeave("stay");
            this.showCanvas();
            return true;
        }
        this.undoDiscard = null;
        const may = this.mayLeave();
        if (may !== true && !(await may)) return false;
        try {
            const wf = await RpcApi.GetDroneCommand(TabRpcClient, { id });
            if (wf) {
                // Reset the layout state in the same batch as the draft swap: the canvas's
                // layout effect must see the new opening with the new graph, never request
                // a layout for the graph being replaced, and never have its new ask
                // invalidated by a clear landing after it.
                batch(() => {
                    this.clearDerivedPositions();
                    const openingMode = defaultLayoutMode(wf.graph.nodes);
                    this._openedInAuto = openingMode === "auto";
                    this.setLayoutMode(openingMode);
                    this.setDraft(wf);
                });
                this._changed[1](null);
                this.markBase(wf);
                this.setSelected(null);
                this.setViewport(wf.viewport ?? defaultViewport());
                this.dispatchIfAlive({ type: "Reset" }, "user");
                this.showCanvas();
                await this.refreshRuns(id);
                void this.refreshPayloadSchema(id);
                return true;
            }
        } catch (e) {
            this.setError(`Failed to open drone: ${(e as Error).message ?? e}`);
        }
        // The draft stays, so its edits still ask before anything takes its place.
        (this.undoDiscard as (() => void) | null)?.();
        return false;
    }

    /** Start a fresh drone in the canvas. What `seed` puts on it is part of the start, not an unsaved edit. */
    newDrone(seed?: () => void): void {
        this.leaveDraft(() => {
            this.startBlankDraft();
            seed?.();
            this.kept = droneContent(this.draftAtom());
        });
    }

    private startBlankDraft(): void {
        this.showCanvas();
        this.base = null;
        this._changed[1](null);
        batch(() => {
            this.clearDerivedPositions();
            this._openedInAuto = true;
            this.setLayoutMode("auto");
            this.setDraft(BLANK_DRONE());
            this.setSelected(null);
            this.setViewport(defaultViewport());
        });
        this.setRuns([]);
        this.payloadSchemaAsk++;
        this.setPayloadSchema(null);
        this.dispatchIfAlive({ type: "Reset" }, "user");
        if (this.activeRunUnsub) {
            this.activeRunUnsub();
            this.activeRunUnsub = null;
        }
    }

    /** Persist the current draft. Returns the saved id. */
    async save(): Promise<string | null> {
        // What is typed in the open trigger form is part of the drone being saved. A form with errors shows them instead.
        if (this.openForm?.edited() && !this.openForm.commit()) return null;
        // In Auto, bake the current derived positions in as the stored ones before saving:
        // derived positions are view state, but a node added in Auto carries a viewport/drop
        // position, and saving position-less nodes at (0,0) beside it would reopen the graph
        // in Manual as an overlap — not the layout the person saw. Baking at save (never on
        // resize) keeps the saved graph the layout on screen; the session stays in Auto.
        if (this._layoutMode[0]() === "auto") this.bakeDerivedPositions();
        // Fold the live canvas viewport into the draft store so it
        // persists with the graph.
        this.setDraftStore("viewport", { ...this.viewportAtom() });
        const wf = this.draftAtom();
        // A trigger that exists only in this draft goes to srv with no id; it assigns the real one.
        const toSave =
            wf.triggers?.some((t) => t.id.startsWith(UNSAVED_TRIGGER_PREFIX)) ?? false
                ? { ...wf, triggers: wf.triggers!.map((t) => (t.id.startsWith(UNSAVED_TRIGGER_PREFIX) ? { ...t, id: "" } : t)) }
                : wf;
        this.saving = true;
        try {
            const saved = await this.upsertFrom(toSave);
            this.setDraft(saved);
            this._changed[1](null);
            this.markBase(saved);
            // Saved from the bar while a leave was asking: there is nothing left to ask about.
            void this.answerLeave("stay");
            await this.refreshList();
            return saved.id;
        } catch (e) {
            const why = String((e as Error).message ?? e);
            // srv saved nothing: the drone is not the one this draft was read from. Say so and let the person choose.
            if (why.includes(SAVE_REFUSED_DELETED)) this._changed[1]({ by: "", reloaded: false, deleted: true, stored: wf });
            else if (why.includes(SAVE_REFUSED_CHANGED)) await this.showTheirs(wf.id);
            else this.setError(`Save failed: ${why}`);
            return null;
        } finally {
            this.saving = false;
        }
    }

    /**
     * Upsert `draft`, which says when it was read (`updated_at`), and srv refuses it over a newer save. When the stored
     * content is still the base (only the save time moved), it is sent again with the new time; any content change is
     * refused so the person is asked instead.
     */
    private async upsertFrom(draft: DroneDefinition): Promise<DroneDefinition> {
        try {
            return await RpcApi.UpsertDroneCommand(TabRpcClient, draft);
        } catch (e) {
            const base = this.base;
            if (!base || !String((e as Error).message ?? e).includes(SAVE_REFUSED_CHANGED)) throw e;
            const stored = await RpcApi.GetDroneCommand(TabRpcClient, { id: draft.id });
            if (!stored || droneContent(stored) !== base.content) throw e;
            return await RpcApi.UpsertDroneCommand(TabRpcClient, { ...draft, updated_at: stored.updated_at });
        }
    }

    /** Their newer version of drone `id`, offered beside the unsaved edits. */
    private async showTheirs(id: string): Promise<void> {
        try {
            const st = await RpcApi.GetDroneStateCommand(TabRpcClient, { id });
            const stored = await RpcApi.GetDroneCommand(TabRpcClient, { id });
            if (this.draftAtom().id === id) this._changed[1]({ by: savedByName(st.saved_by), reloaded: false, stored });
        } catch (e) {
            this.setError(`Save failed: ${(e as Error).message ?? e}`);
        }
    }

    /** The open drone was deleted elsewhere: keep what is on the canvas as a drone of its own. */
    async saveAsNew(): Promise<void> {
        this.base = null;
        this._changed[1](null);
        this.setDraftStore(
            produce((d) => {
                d.id = "";
                d.created_at = 0;
                d.updated_at = 0;
                // Its triggers went with it: each is a new one.
                for (const trigger of d.triggers ?? []) trigger.id = `${UNSAVED_TRIGGER_PREFIX}${++this._unsavedTriggerSeq}`;
            })
        );
        await this.save();
    }

    /** Save (if needed) then run. */
    async run(): Promise<void> {
        let id = this.draftAtom().id;
        if (!id) {
            const saved = await this.save();
            if (!saved) return;
            id = saved;
        } else {
            // Always save current canvas state before running.
            const ok = await this.save();
            if (!ok) return;
        }
        this.setRunning(true);
        // Reset folded run state BEFORE the RPC fires (reagent P2 on
        // #848): if the RPC throws, we still want the prior run's
        // blockResults / output / error cleared so the inspector
        // doesn't show stale results alongside the new error banner.
        this.dispatchIfAlive({ type: "Reset" }, "user");
        try {
            const r = await RpcApi.RunDroneCommand(TabRpcClient, { drone_id: id });
            // The dispose-during-await race: if `dispose()` ran while
            // we were awaiting the RPC, `this.disposed === true` now
            // and `dispatchIfAlive` no-ops below. `subscribeRun`
            // creates a MPS listener — gate it too so we don't leak
            // the subscription past dispose (reagent P1 on #848).
            if (this.disposed) return;
            this.dispatchIfAlive(
                { type: "RunStarted", runId: r.run_id, droneId: id },
                "user",
            );
            this.subscribeRun(r.run_id, id);
            // Backend inserts a `running` placeholder row synchronously
            // before this RPC resolves; the subscription above picks up
            // `RunDone` / `RunFailed` and re-refreshes the runs list
            // (Phase 1.5 PR 3, #830).
            await this.refreshRuns(id);
            if (this.disposed) return;
            this.seedFromRunningRow(r.run_id);
            // Race recovery: ultra-fast drones can finish + persist
            // their final row before we subscribe (codex P2 on #843).
            // Dispatched as `BackfilledFromRow`, the reducer treats
            // backfill as the authoritative final state.
            this.maybeBackfillFromTerminalRun(r.run_id, id);
        } catch (e) {
            this.setError(`Run failed: ${(e as Error).message ?? e}`);
        } finally {
            this.setRunning(false);
        }
    }

    /** Subscribe to `dronerun:<runId>` MPS events for the active run.
     *  Replaces any prior subscription. The backend publishes one event
     *  per `RunEvent` variant — we route every event into the slot
     *  reducer and refresh the run row on terminal events. */
    private subscribeRun(runId: string, droneId: string): void {
        if (this.activeRunUnsub) {
            this.activeRunUnsub();
            this.activeRunUnsub = null;
        }
        this.activeRunUnsub = onMuxEvent(`dronerun:${runId}`, (data) => {
            this.dispatchWireEvent(data);
            if (data.kind === "run_done" || data.kind === "run_failed" || data.kind === "run_cancelled") {
                // Backend writes the row update BEFORE publishing
                // the terminal event (codex P2 on #843), so a
                // refresh here lands the final state.
                void this.refreshRuns(droneId).then(() => this.reconcileTerminalRun(runId, droneId));
                if (this.activeRunUnsub) {
                    this.activeRunUnsub();
                    this.activeRunUnsub = null;
                }
            }
        }, "");
    }

    /** Translate a wire `RunEvent` into a slice-#10 command. */
    private dispatchWireEvent(ev: RunEvent): void {
        switch (ev.kind) {
            case "run_started":
                // RunStarted already dispatched eagerly from `run()` —
                // the wire event is redundant. Skip to avoid double-firing.
                break;
            case "block_started":
                if (ev.block_id) {
                    this.dispatchIfAlive({
                        type: "BlockStarted",
                        blockId: ev.block_id,
                    });
                }
                break;
            case "block_done":
                if (ev.block_id) {
                    this.dispatchIfAlive({
                        type: "BlockDone",
                        blockId: ev.block_id,
                        output: ev.output,
                    });
                }
                break;
            case "block_error":
                if (ev.block_id) {
                    this.dispatchIfAlive({
                        type: "BlockError",
                        blockId: ev.block_id,
                        error: ev.error ?? "block failed",
                    });
                }
                break;
            case "run_done":
                this.dispatchIfAlive({
                    type: "RunDone",
                    output: ev.output ?? "",
                });
                break;
            case "run_failed":
                this.dispatchIfAlive({
                    type: "RunFailed",
                    error: ev.error ?? "run failed",
                });
                break;
            case "run_cancelled":
                // The inspector has no separate cancelled state yet: it shows the
                // run as ended, with the reason in the error line.
                this.dispatchIfAlive({
                    type: "RunFailed",
                    error: `Stopped: ${ev.reason ?? "cancelled"}`,
                });
                break;
            case "waiting":
                if (ev.block_id) {
                    this.dispatchIfAlive({
                        type: "BlockWaiting",
                        blockId: ev.block_id,
                        // An approval's wait carries its label and no key (the key stays inside
                        // AgentMux); a timed wait carries resume_at, an event wait its key.
                        waitingOnPerson: ev.on !== undefined && ev.key === undefined && ev.resume_at === undefined,
                    });
                }
                break;
            case "agent_slot":
                if (ev.block_id) this.dispatchIfAlive({ type: "BlockAgentSlot", blockId: ev.block_id, waiting: ev.waiting });
                break;
            case "wait_ended":
                if (ev.block_id) this.dispatchIfAlive({ type: "BlockWaitEnded", blockId: ev.block_id });
                break;
            case "needs_attention":
                if (ev.block_id) {
                    this.dispatchIfAlive({ type: "BlockNeedsAttention", blockId: ev.block_id, reason: ev.reason });
                }
                break;
            case "attention_answered":
                if (ev.block_id) {
                    this.dispatchIfAlive({ type: "AttentionAnswered", blockId: ev.block_id, choice: ev.choice });
                }
                break;
            case "loop_iteration":
                if (ev.block_id) {
                    this.dispatchIfAlive({ type: "LoopIteration", blockId: ev.block_id, iteration: ev.iteration });
                }
                break;
        }
    }

    /** Dispatch one terminal run row's persisted block states as the authoritative final fold. */
    private backfillFromRow(row: DroneRun, runId: string, droneId: string): void {
        const blocks = Object.entries(row.block_states ?? {}).map(
            ([blockId, st]) => ({
                blockId,
                status: st.status,
                output: st.output,
                error: st.error,
            }),
        );
        this.dispatchIfAlive(
            {
                type: "BackfilledFromRow",
                runId,
                droneId,
                status: row.status === "done" ? "done" : "failed",
                output: row.output,
                error: row.status === "cancelled" ? `Stopped: ${row.error}` : row.error,
                blocks,
            },
            "system",
        );
    }

    /** Show on the canvas the steps that started before we subscribed: their events went to no one, the row has them. */
    private seedFromRunningRow(runId: string): void {
        const row = this.runsAtom().find((r) => r.id === runId);
        if (!row || this.terminalRow(runId)) return;
        const blocks: { blockId: string; status: "running" | "waiting-for-slot" }[] = [];
        for (const [blockId, step] of Object.entries(row.block_states ?? {})) {
            // srv marks a step that waits for an agent slot `pending`. A run that is waiting or needs attention may hold
            // a step at its Wait or Approval under `running`, so those are left to their own events.
            if (step.status === "pending") blocks.push({ blockId, status: "waiting-for-slot" });
            else if (step.status === "running" && row.status === "running") blocks.push({ blockId, status: "running" });
        }
        if (blocks.length > 0) this.dispatchIfAlive({ type: "SeededFromRow", runId, blocks }, "system");
    }

    private terminalRow(runId: string): DroneRun | undefined {
        const row = this.runsAtom().find((r) => r.id === runId);
        return row && (row.status === "done" || row.status === "failed" || row.status === "cancelled") ? row : undefined;
    }

    /**
     * After a streamed run terminates, reconcile the canvas with the persisted row even when streamed
     * results already exist: blocks the executor skipped never emit a block event, so only the row
     * carries their final `skipped` status.
     */
    private reconcileTerminalRun(runId: string, droneId: string): void {
        // Another run started, or another drone opened, while the terminal refresh was in flight:
        // this run's row is no longer what the canvas shows, so its backfill must not land.
        if (this.activeRunIdAtom() !== runId) return;
        const row = this.terminalRow(runId);
        if (row) this.backfillFromRow(row, runId, droneId);
    }

    /** Look up the active run in the just-refreshed runs list and, if
     *  it's already terminal, dispatch `BackfilledFromRow` so the slot
     *  populates `blockResults` from persistence. Covers the codex P2
     *  race for fast drones whose events fire before we subscribe. */
    private maybeBackfillFromTerminalRun(runId: string, droneId: string): void {
        // If streaming events already populated, the reducer treats
        // backfill as authoritative — but the BlockDone events from the
        // stream are equally authoritative. Skip to avoid clobbering
        // a partial-but-correct mid-flight backlog.
        if (Object.keys(this.blockResultsAtom()).length > 0) return;
        // Same switch-mid-refresh race as the terminal reconcile: a newer run owns the canvas now.
        if (this.activeRunIdAtom() !== runId) return;
        const row = this.terminalRow(runId);
        if (!row) return;
        this.backfillFromRow(row, runId, droneId);
        if (this.activeRunUnsub) {
            this.activeRunUnsub();
            this.activeRunUnsub = null;
        }
    }

    /** What this drone can read of what starts it: one answer per job that runs it. A hint only, so a failure shows nothing. */
    async refreshPayloadSchema(droneId: string): Promise<void> {
        // Another drone opened, or a blank one, while this was asked: its answer is not for the canvas now.
        const ask = ++this.payloadSchemaAsk;
        this.setPayloadSchema(null);
        try {
            const schema = await RpcApi.GetDronePayloadSchemaCommand(TabRpcClient, { drone_id: droneId });
            if (!this.disposed && ask === this.payloadSchemaAsk) this.setPayloadSchema(schema);
        } catch {
            // non-fatal
        }
    }

    async refreshRuns(droneId: string): Promise<void> {
        try {
            const list = await RpcApi.ListDroneRunsCommand(TabRpcClient, {
                drone_id: droneId,
                limit: 25,
            });
            this.setRuns(list);
        } catch {
            // non-fatal
        }
    }

    // ── Mutations on the draft graph ─────────────────────────────

    addNode(kind: BlockKind, position: { x: number; y: number }): FlowNode {
        const meta = blockMeta(kind);
        const node: FlowNode = {
            id: makeId(kind),
            position,
            data: { kind, ...meta.defaultData },
            type: kind,
        };
        // Append keeps `<For>`'s keying intact (new id → new row); the
        // existing node DOM is untouched.
        this.setDraftStore("graph", "nodes", (nodes) => [...nodes, node]);
        return node;
    }

    /** Add a node at the center of the currently visible canvas — the
     *  click-a-chip (no-drag) fallback. Inverts the viewport transform
     *  for the screen-center point, then offsets to roughly center the
     *  node body under that point. */
    addNodeAtCenter(kind: BlockKind): FlowNode {
        const v = this.viewportAtom();
        const { w, h } = this._canvasSize[0]();
        const cx = (w / 2 - v.x) / v.zoom - 124; // half of the default node width (248), a rough placement
        const cy = (h / 2 - v.y) / v.zoom - 30;
        return this.addNode(kind, { x: cx, y: cy });
    }

    removeNode(id: string): void {
        // `produce` for the two-array cascade (drop the node + its edges)
        // in one granular transaction.
        this.setDraftStore(
            produce((d) => {
                d.graph.nodes = d.graph.nodes.filter((n) => n.id !== id);
                d.graph.edges = d.graph.edges.filter(
                    (e) => e.source !== id && e.target !== id,
                );
            }),
        );
        if (this.selectedAtom() === id) this.setSelected(null);
    }

    updateNodeData(id: string, patch: Record<string, unknown>): void {
        // Path mutation: touches only the matched node's `data` binding.
        this.setDraftStore(
            "graph",
            "nodes",
            (n) => n.id === id,
            "data",
            (data) => ({ ...data, ...patch }),
        );
    }

    moveNode(id: string, position: { x: number; y: number }): void {
        // The hot path during a drag — updates ONLY this node's
        // `position`, so its `<For>` row's transform binding re-runs and
        // nothing else does. This is the whole point of the store.
        this.setDraftStore("graph", "nodes", (n) => n.id === id, "position", position);
    }

    addEdge(edge: Omit<FlowEdge, "id">): void {
        const e: FlowEdge = { id: `e_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`, ...edge };
        this.setDraftStore("graph", "edges", (edges) => [...edges, e]);
    }

    removeEdge(id: string): void {
        this.setDraftStore("graph", "edges", (edges) => edges.filter((e) => e.id !== id));
        if (this.selectedEdgeAtom() === id) this.setSelectedEdge(null);
    }

    /** Validate a proposed connection before it becomes an edge:
     *  - no self-loop,
     *  - no duplicate (same source/handle → same target/handle),
     *  - compatible port types (`any` matches anything),
     *  - no cycle (keeps the graph a DAG for the executor's topo sort). */
    canConnect(c: {
        source: string;
        sourceHandle?: string;
        target: string;
        targetHandle?: string;
    }): boolean {
        if (c.source === c.target) return false;
        const graph = this.draftAtom().graph;
        const src = graph.nodes.find((n) => n.id === c.source);
        const dst = graph.nodes.find((n) => n.id === c.target);
        if (!src || !dst) return false;
        const srcH = c.sourceHandle ?? "out";
        const dstH = c.targetHandle ?? "in";
        // Single-input occupancy: each declared input handle takes exactly
        // one wire, so reject a second edge into an already-wired input
        // (this also covers exact duplicates). A multi-incoming join would
        // require the registry to declare multiple input handles.
        if (graph.edges.some((e) => e.target === c.target && (e.targetHandle ?? "in") === dstH))
            return false;
        const outType =
            blockMeta(src.data.kind as BlockKind).outputs.find((h) => h.id === srcH)?.type ?? "any";
        const inType =
            blockMeta(dst.data.kind as BlockKind).inputs.find((h) => h.id === dstH)?.type ?? "any";
        if (outType !== "any" && inType !== "any" && outType !== inType) return false;
        // Cycle check: if the target can already reach the source, adding
        // source→target would close a loop.
        if (this.reaches(c.target, c.source)) return false;
        return true;
    }

    /** Can `from` reach `to` by following edge direction? (iterative DFS) */
    private reaches(from: string, to: string): boolean {
        const edges = this.draftAtom().graph.edges;
        const seen = new Set<string>();
        const stack = [from];
        while (stack.length) {
            const cur = stack.pop() as string;
            if (cur === to) return true;
            if (seen.has(cur)) continue;
            seen.add(cur);
            for (const e of edges) if (e.source === cur) stack.push(e.target);
        }
        return false;
    }

    /** Validate then add an edge. Returns whether it was added. */
    connect(c: {
        source: string;
        sourceHandle?: string;
        target: string;
        targetHandle?: string;
    }): boolean {
        if (!this.canConnect(c)) return false;
        this.addEdge(c);
        return true;
    }

    setName(name: string): void {
        this.setDraftStore("name", name);
    }

    // --- When to run: the drone's triggers, part of the draft like the graph. Editing them
    // here only changes the draft; the builder's Save persists steps and triggers together
    // (and the ids srv assigns to new triggers come back with the saved definition).
    // Pause/resume/run-now are operational instead: jobs.act on the trigger id, no revision
    // bump; after one lands, the trigger's recorded state is re-read into the draft so the
    // tiles show it without losing unsaved builder edits.

    /** The draft's triggers ("When to run"), as stored: empty for a drone that has none. */
    triggersAtom: Accessor<DroneTrigger[]> = () => this.draftAtom().triggers ?? [];

    /** Counts client-only ids minted for triggers srv has not been given yet. */
    private _unsavedTriggerSeq = 0;

    /**
     * Add a trigger to the draft, or replace the one with its id. A trigger with no id yet gets a
     * client-only one (see UNSAVED_TRIGGER_PREFIX) so several new triggers stay distinct tiles
     * until the save that hands them to srv; srv assigns the real ids then.
     */
    upsertTrigger(trigger: DroneTrigger): void {
        const next = trigger.id ? trigger : { ...trigger, id: `${UNSAVED_TRIGGER_PREFIX}${++this._unsavedTriggerSeq}` };
        this.setDraftStore(
            produce((d) => {
                const list = (d.triggers ??= []);
                const i = list.findIndex((t) => t.id === next.id);
                if (i >= 0) list[i] = next;
                else list.push(next);
            })
        );
    }

    /** Remove a trigger from the draft (the removal is saved with the drone). */
    removeTrigger(id: string): void {
        this.setDraftStore(
            produce((d) => {
                d.triggers = (d.triggers ?? []).filter((t) => t.id !== id);
            })
        );
    }

    /**
     * Pause, resume or run one trigger now, through jobs.act (job_id = trigger id). On a
     * pause/resume the recorded state is re-read into the draft's matching trigger; run-now
     * only reports its outcome.
     */
    async actOnTrigger(id: string, action: "pause" | "resume" | "run_now", confirmTurnOn = false): Promise<JobsActResult> {
        const result = await RpcApi.JobsActCommand(TabRpcClient, { action, job_id: id, ...(confirmTurnOn ? { confirm_turn_on: true } : {}) });
        if (result.ok && action !== "run_now") await this.refreshTriggerState(id);
        return result;
    }

    /** Re-read the saved drone and copy each trigger's operational state (enabled, paused reason) into the draft by id. */
    private async refreshTriggerState(onlyId?: string): Promise<void> {
        const droneId = this.draftAtom().id;
        if (!droneId) return;
        try {
            const fresh = await RpcApi.GetDroneCommand(TabRpcClient, { id: droneId });
            const byId = new Map((fresh.triggers ?? []).map((t) => [t.id, t]));
            this.setDraftStore(
                produce((d) => {
                    for (const t of d.triggers ?? []) {
                        if (onlyId && t.id !== onlyId) continue;
                        const saved = byId.get(t.id);
                        if (saved) {
                            t.enabled = saved.enabled;
                            t.paused_reason = saved.paused_reason;
                        }
                    }
                })
            );
            void this.refreshPayloadSchema(droneId);
        } catch {
            // The tiles re-read on the next open; a failed re-read must not lose the edit in hand.
        }
    }

    /** Validation surface read by the NodeTypeBar before enabling Run. */
    validate(): { ok: boolean; errors: string[] } {
        const errors: string[] = [];
        const graph = this.draftAtom().graph;
        if (graph.nodes.length === 0) {
            errors.push("Drone is empty.");
        }
        const responses = graph.nodes.filter((n) => n.data.kind === "response").length;
        if (responses === 0) errors.push("Drone needs exactly one Response block.");
        if (responses > 1) errors.push("Only one Response block per drone.");
        return { ok: errors.length === 0, errors };
    }

    dispose(): void {
        if (this.disposed) return;
        this.disposed = true;
        live.delete(this);
        this.stopHolding();
        this.dronesChangedUnsub?.();
        this.dronesChangedUnsub = null;
        this.reconnectUnsub?.();
        this.reconnectUnsub = null;
        if (this.activeRunUnsub) {
            this.activeRunUnsub();
            this.activeRunUnsub = null;
        }
        dispatchDroneRun(this.blockId, { type: "Disposed" });
        unregisterPane(this.blockId);
    }

    /** Guarded dispatch — every async path that could resolve after
     *  `dispose()` (e.g. an in-flight `run()` whose `refreshRuns`
     *  finishes after the pane unmounts) routes through this helper
     *  so the dispatch never lands on an unregistered slot.
     *  Codex P2 on PR #844 (dispose idempotency) generalized: the
     *  same race exists for ANY post-dispose dispatch, not just a
     *  second `Disposed`. */
    private dispatchIfAlive(
        command: Parameters<typeof dispatchDroneRun>[1],
        source?: Parameters<typeof dispatchDroneRun>[2],
    ): void {
        if (this.disposed) return;
        dispatchDroneRun(this.blockId, command, source);
    }
}

function makeId(prefix: string): string {
    return `${prefix}_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;
}

/** The same value with its keys in order and nothing undefined, so two copies of one drone compare equal however they were built. */
function inOrder(v: unknown): unknown {
    if (Array.isArray(v)) return v.map(inOrder);
    if (v && typeof v === "object") {
        return Object.fromEntries(
            Object.entries(v as Record<string, unknown>)
                .filter(([, x]) => x !== undefined)
                .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
                .map(([k, x]) => [k, inOrder(x)])
        );
    }
    return v;
}

/**
 * What the person edits in a drone: its name, description, each node's id, position, type and data, each edge's ends, and
 * its triggers. The viewport is not an edit, and neither is what the canvas keeps on a node for itself (selection, measured
 * size) or the order srv and the pane write a node's keys in: an untouched pane must compare equal to what it loaded.
 */
export function droneContent(d: DroneDefinition): string {
    const nodes = (d.graph?.nodes ?? []).map((n) => ({ id: n.id, position: { x: n.position?.x ?? 0, y: n.position?.y ?? 0 }, type: n.type ?? "", data: n.data }));
    const edges = (d.graph?.edges ?? []).map((e) => ({ id: e.id, source: e.source, target: e.target, sourceHandle: e.sourceHandle ?? "", targetHandle: e.targetHandle ?? "" }));
    // Triggers are edited like the graph, so a trigger-only edit is a change. Operational state and authorship metadata
    // are left out, the same trigger fields srv's revision leaves out; a not-yet-saved trigger carries a client-only id
    // the stored copy cannot match.
    const triggers = (d.triggers ?? []).map((trigger) => ({
        ...trigger,
        id: trigger.id.startsWith(UNSAVED_TRIGGER_PREFIX) ? "" : trigger.id,
        enabled: undefined,
        paused_reason: undefined,
        owner: undefined,
        created_by: undefined,
        created_by_uid: undefined,
        last_written_by: undefined,
    }));
    return JSON.stringify(inOrder([d.name ?? "", d.description ?? "", nodes, edges, triggers]));
}

/** Who saved: an agent's name, or a plain word for a person's other window. */
function savedByName(savedBy: string): string {
    return savedBy.startsWith("agent:") ? savedBy.slice("agent:".length) : t("drone.changed.someone");
}

/** The open drone was saved by someone else: `reloaded` when the pane had no unsaved edits and now shows theirs.
 *  `deleted` when it is gone, found on saving. */
type DroneChangedNotice = { by: string; reloaded: boolean; deleted?: boolean; stored: DroneDefinition };

/** What srv's `upsertdrone` says when it saves nothing (`drone_handlers::upsert_drone_from_client`). */
const SAVE_REFUSED_CHANGED = "drone-changed:";
const SAVE_REFUSED_DELETED = "drone-deleted:";
