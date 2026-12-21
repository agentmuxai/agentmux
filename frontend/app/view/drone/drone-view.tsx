// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createMemo, createResource, createSignal, For, onCleanup, onMount, Show, untrack, type Accessor, type JSX, type Setter } from "solid-js";
import { beginDrag, endDrag, session, type DragEndReason } from "@/app/drag/drag-session";

import { RpcApi } from "@/app/store/rpc-api";
import { NodeStatusBadge } from "./drone-node-status";
import { TabRpcClient } from "@/app/store/rpc-util";
import { showCopyContextMenu, showTextInputContextMenu } from "@/app/store/contextmenu";
import { t } from "@/app/i18n/i18n";
import { BLOCK_KINDS, blockMeta } from "./block-registry";
import { DRONE_SECTIONS, type DroneSection } from "./drone-sections";
import { DroneJobsSection } from "./drone-jobs-section";
import { MoreFields } from "./drone-more-fields";
import { AgentPicker } from "./drone-agent-picker";
import { nodeLabel, nodeSummary, readAgentRef, truncate, type AgentRefShape } from "./drone-node-summary";
import { EDITOR_W, editorOverlayStyle } from "./drone-node-editor-placement";
import { boxOf, boxOutsideView, fitViewFor } from "./drone-fit";
import { columnsFor } from "./drone-layout";

export { nodeSummary };
import type { DroneViewModel } from "./drone-model";
import { bezierPath, displayPos, nodeCopyEntries, portFlowPos, portOffsetY, runCopyEntries, TILE_H, TILE_W } from "./drone-canvas-helpers";

export { nodeCopyEntries, runCopyEntries, TILE_H, TILE_W } from "./drone-canvas-helpers";
import { DroneChangedNotice } from "./drone-changed-notice";
import { DroneLanding } from "./drone-landing";
import { DroneTemplatePicker } from "./drone-template-picker";
import { TriggerCard } from "./drone-trigger-card";
import { DroneApprovals } from "./drone-approval-cards";
import { ApprovalFields } from "./drone-approval-fields";
import type { BlockKind, FlowEdge, FlowNode } from "./drone-types";
import "./drone-view.scss";
import type { Bundle } from "@/app/store/rpc-api";
import { Button, CloseButton, Field, TabbedPane, TextArea, TextInput, useField } from "@/app/element/ui";
import { focusWhenRendered } from "@/util/focusutil";
import { isModKey } from "@/util/platformutil";
import { tip } from "@/app/element/tip";
import { describeRef, judge, triggerPathsIn } from "./payload-schema";
import { apiAuthFields, apiAuthPatch, type ApiAuthFields, type ApiAuthHow } from "./api-auth";
import { GITHUB_PRESETS, githubPresetById, githubPresetPatch, githubRepoOf, presetOptionLabel, PRESET_TEXT, type GithubPreset } from "./github-presets";

// The node kind this window is dragging from a top bar, read by the canvas's
// drop handler. On the drag session, so every drone pane in the window sees it.
const dragKind = (): BlockKind | null => {
    const s = session();
    return s?.kind === "drone-kind" ? ((s.payload?.droneKind as BlockKind | undefined) ?? null) : null;
};
const endChipDrag = (reason: DragEndReason) => {
    if (session()?.kind === "drone-kind") endDrag(reason);
};

export const DroneView = (props: { model: DroneViewModel }): JSX.Element => {
    const m = props.model;
    const [templatesOpen, setTemplatesOpen] = createSignal(false);
    const section = m.sectionAtom;
    // The Jobs view mounts the first time its section is shown, then stays mounted (as the other section panes do),
    // so switching back keeps its selection and an open panel. A pane opened on Drones never touches the Jobs model.
    const [jobsShown, setJobsShown] = createSignal(section() === "jobs");
    createEffect(() => {
        if (section() === "jobs") setJobsShown(true);
    });

    return (
        <div class="drone-pane">
            <TabbedPane
                class="drone-tabs"
                items={DRONE_SECTIONS.items.map((s) => ({ id: s.id, label: s.label, icon: s.icon }))}
                value={section()}
                onChange={(id) => m.selectSection(id as DroneSection)}
                ariaLabel={t("drone.sections.aria")}
                panelClass="drone-tab-panel"
            >
                <div class="drone-section-pane" classList={{ "is-hidden": section() !== "jobs" }}>
                    <Show when={jobsShown()}>
                        <DroneJobsSection model={m} />
                    </Show>
                </div>
                <div class="drone-section-pane" classList={{ "is-hidden": section() !== "drones" }}>
                    <div class="drone-drones-pane" data-testid="drone-drones-section">
                        <Show when={m.screenAtom() === "canvas"} fallback={<DroneLanding model={m} />}>
                            <NodeTypeBar model={m} onTemplates={() => setTemplatesOpen(!templatesOpen())} />
                            <DroneChangedNotice model={m} />
                            <div class="drone-stage">
                                <Show when={templatesOpen()}>
                                    <DroneTemplatePicker model={m} onClose={() => setTemplatesOpen(false)} />
                                </Show>
                                <TriggerCard model={m} />
                                <DroneApprovals droneId={() => m.draftAtom().id} />
                                <div class="drone-stage-body">
                                    <Canvas model={m} />
                                    <RunPanel model={m} />
                                </div>
                            </div>
                        </Show>
                    </div>
                </div>
            </TabbedPane>
        </div>
    );
};

DroneView.displayName = "DroneView";

// ── Top node-type bar ─────────────────────────────────────────────────
//
// The only permanent chrome. Left: drone name + open/new/save/run.
// Center: the horizontal row of draggable emoji node-type chips.
// Everything below this bar is canvas.

const NodeTypeBar = (p: { model: DroneViewModel; onTemplates: () => void }): JSX.Element => {
    const m = p.model;
    const validation = () => m.validate();
    let nameEl!: HTMLInputElement;
    return (
        <header class="drone-bar" style={{ zoom: m.zoom() }}>
            <TextInput
                variant="plain"
                ref={nameEl}
                class="drone-bar-name"
                value={m.draftAtom().name}
                onInput={(e) => m.setName(e.currentTarget.value)}
                onContextMenu={showTextInputContextMenu}
                placeholder={t("drone.view.untitled")}
                aria-label={t("drone.view.name")}
            />

            <div class="drone-bar-types" role="toolbar" aria-label={t("drone.view.nodeTypes")}>
                <For each={BLOCK_KINDS}>{(kind) => <NodeChip model={m} kind={kind} />}</For>
            </div>

            <div class="drone-bar-actions">
                <Button class="drone-btn" onClick={() => m.showCards()} data-testid="drone-back-to-drones">
                    {t("drone.landing.back")}
                </Button>
                <Button
                    class="drone-btn"
                    onClick={() => {
                        m.newDrone();
                        focusWhenRendered(() => nameEl, { select: true });
                    }}
                >
                    {t("drone.view.new")}
                </Button>
                <Button class="drone-btn" onClick={() => p.onTemplates()}>
                    {t("drone.templates.open")}
                </Button>
                <Button class="drone-btn" onClick={() => m.save()}>
                    {t("drone.view.save")}
                </Button>
                <Button
                    tone="accent"
                    class="drone-btn drone-btn--primary"
                    disabled={!validation().ok || m.runningAtom()}
                    title={validation().errors.join(" · ")}
                    onClick={() => m.run()}
                >
                    {m.runningAtom() ? t("drone.trigger.running") : t("drone.trigger.run")}
                </Button>
            </div>

            <Show when={m.errorAtom()}>
                <div class="drone-error" role="alert">
                    {m.errorAtom()}
                </div>
            </Show>
        </header>
    );
};

const NodeChip = (p: { model: DroneViewModel; kind: BlockKind }): JSX.Element => {
    const meta = blockMeta(p.kind);
    return (
        <Button
            tone="quiet"
            class="drone-chip"
            style={{ "--block-color": meta.color }}
            draggable={true}
            title={meta.description}
            aria-label={t("drone.view.chipLabel", { label: meta.label })}
            onDragStart={(e) => {
                beginDrag("drone-kind", undefined, { droneKind: p.kind });
                if (e.dataTransfer) {
                    e.dataTransfer.effectAllowed = "copy";
                    // Fallback channel in case the signal is cleared.
                    e.dataTransfer.setData("application/x-drone-kind", p.kind);
                }
            }}
            onDragEnd={() => endChipDrag("dragend")}
            onClick={() => p.model.addNodeAtCenter(p.kind)}
        >
            <span class="drone-chip-emoji">{meta.emoji}</span>
            <span class="drone-chip-label">{meta.label}</span>
        </Button>
    );
};

// ── Canvas ────────────────────────────────────────────────────────────
//
// A custom SolidJS SVG/HTML canvas (NOT a flow library). There is no
// production-grade SolidJS flow lib — React Flow is React-only and the one
// Solid port is a single-maintainer alpha — and the model is already
// xyflow-shaped, so we own the canvas and borrow only math where it pays
// off. The viewport transform + pointer drag are hand-rolled (spec §3.1).
// Supports: drag-from-bar to create, node drag, pan/zoom + fit, and
// port-to-port drag wiring. See SPEC_DRONE_CANVAS_NODE_EDITOR_2026_06_05.md.

const ZMIN = 0.2,
    ZMAX = 2.5;
const clampZoom = (z: number) => Math.min(ZMAX, Math.max(ZMIN, z));

interface NodeDrag {
    id: string;
    sx: number;
    sy: number;
    ox: number;
    oy: number;
    zoom: number;
}
interface PanDrag {
    sx: number;
    sy: number;
    ox: number;
    oy: number;
    moved: boolean;
}
interface ConnDrag {
    sourceId: string;
    sourceHandle: string;
    x1: number;
    y1: number;
    x2: number;
    y2: number;
}

/**
 * What the canvas's gestures share: the model, the element, the drag in
 * progress, and the window listeners that follow it (each needs one identity
 * so it can be removed again).
 */
interface CanvasState {
    m: DroneViewModel;
    el: HTMLDivElement;
    drag: NodeDrag | null;
    pan: PanDrag | null;
    conn: Accessor<ConnDrag | null>;
    setConn: Setter<ConnDrag | null>;
    nodeMove: (e: PointerEvent) => void;
    nodeUp: () => void;
    panMove: (e: PointerEvent) => void;
    panUp: () => void;
    connMove: (e: PointerEvent) => void;
    connUp: (e: PointerEvent) => void;
}

function createCanvasState(m: DroneViewModel): CanvasState {
    const [conn, setConn] = createSignal<ConnDrag | null>(null);
    const s: CanvasState = {
        m,
        el: undefined as unknown as HTMLDivElement, // set by the canvas's ref
        drag: null,
        pan: null,
        conn,
        setConn,
        nodeMove: (e) => onNodeMove(s, e),
        nodeUp: () => onNodeUp(s),
        panMove: (e) => onPanMove(s, e),
        panUp: () => onPanUp(s),
        connMove: (e) => onConnMove(s, e),
        connUp: (e) => onConnUp(s, e),
    };
    return s;
}

// ── viewport transform (pan / zoom) ─────────────────────────────

const vpStyle = (m: DroneViewModel) => {
    const v = m.viewportAtom();
    return {
        transform: `translate(${v.x}px, ${v.y}px) scale(${v.zoom})`,
        "transform-origin": "0 0",
    };
};

function onWheel(s: CanvasState, e: WheelEvent) {
    const { m } = s;
    // Let scrollable areas inside nodes (class "nowheel") scroll
    // their content instead of zooming the canvas.
    if ((e.target as HTMLElement | null)?.closest(".nowheel")) return;
    // Ctrl/Cmd+scroll is the shared pane zoom (the window's handler), not the graph's.
    if (isModKey(e)) return;
    // The graph's own zoom. Stopped here, so the window's zoom handler, which takes Ctrl or Cmd
    // on any platform, doesn't also zoom the pane: a macOS pinch is a Ctrl+wheel.
    e.preventDefault();
    e.stopPropagation();
    const rect = s.el.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const v = m.viewportAtom();
    const zoom = clampZoom(v.zoom * (e.deltaY < 0 ? 1.1 : 1 / 1.1));
    // Anchor the flow-point under the cursor so zoom feels natural.
    const fx = (mx - v.x) / v.zoom;
    const fy = (my - v.y) / v.zoom;
    m.setViewport({ zoom, x: mx - fx * zoom, y: my - fy * zoom });
}

function zoomByCenter(s: CanvasState, factor: number) {
    const { m } = s;
    const rect = s.el.getBoundingClientRect();
    const cx = rect.width / 2,
        cy = rect.height / 2;
    const v = m.viewportAtom();
    const zoom = clampZoom(v.zoom * factor);
    const fx = (cx - v.x) / v.zoom;
    const fy = (cy - v.y) / v.zoom;
    m.setViewport({ zoom, x: cx - fx * zoom, y: cy - fy * zoom });
}

/** The box the drawn tiles cover: in Auto the derived positions, in Manual the stored ones. */
function drawnBox(s: CanvasState) {
    return boxOf(s.m.draftAtom().graph.nodes.map((n) => displayPos(s.m, n)), { width: TILE_W, height: TILE_H });
}

function fitView(s: CanvasState) {
    const { m } = s;
    const box = drawnBox(s);
    if (!box) {
        m.setViewport({ x: 0, y: 0, zoom: 1 });
        return;
    }
    const rect = s.el.getBoundingClientRect();
    m.setViewport(fitViewFor(box, { w: rect.width, h: rect.height }, clampZoom));
}

// ── node drag (zoom-aware: divide client delta by zoom) ─────────

function onNodeMove(s: CanvasState, e: PointerEvent) {
    const { m, drag } = s;
    if (!drag) return;
    const dx = (e.clientX - drag.sx) / drag.zoom;
    const dy = (e.clientY - drag.sy) / drag.zoom;
    m.moveNode(drag.id, { x: drag.ox + dx, y: drag.oy + dy });
}

function onNodeUp(s: CanvasState) {
    s.drag = null;
    window.removeEventListener("pointermove", s.nodeMove);
}

function onNodePointerDown(s: CanvasState, e: PointerEvent, n: FlowNode) {
    const { m } = s;
    if (e.button !== 0) return; // left-button drag only
    const t = e.target as HTMLElement;
    if (t.closest(".nodrag") || t.closest(".drone-node-close")) return;
    e.stopPropagation(); // don't let the canvas start a pan
    m.setSelected(n.id);
    m.setSelectedEdge(null);
    // In Auto the positions are derived, not the person's to drag: selecting still works
    // (the editor overlay opens), and "Tidy up" hands the placements over to Manual.
    if (m.layoutModeAtom() === "auto") return;
    s.drag = {
        id: n.id,
        sx: e.clientX,
        sy: e.clientY,
        ox: n.position.x,
        oy: n.position.y,
        zoom: m.viewportAtom().zoom,
    };
    window.addEventListener("pointermove", s.nodeMove);
    window.addEventListener("pointerup", s.nodeUp, { once: true });
}

// ── canvas pan (drag empty background or middle-mouse) ──────────

function onPanMove(s: CanvasState, e: PointerEvent) {
    const { m, pan } = s;
    if (!pan) return;
    const dx = e.clientX - pan.sx,
        dy = e.clientY - pan.sy;
    if (Math.abs(dx) > 2 || Math.abs(dy) > 2) pan.moved = true;
    m.setViewport({ x: pan.ox + dx, y: pan.oy + dy });
}

function onPanUp(s: CanvasState) {
    // A background press that never moved is a click → deselect.
    if (s.pan && !s.pan.moved) s.m.setSelected(null);
    s.pan = null;
    window.removeEventListener("pointermove", s.panMove);
}

const isBackground = (s: CanvasState, t: HTMLElement) =>
    t === s.el ||
    t.classList.contains("drone-viewport") ||
    t.classList.contains("drone-canvas-edges") ||
    t.tagName.toLowerCase() === "svg";

function onCanvasPointerDown(s: CanvasState, e: PointerEvent) {
    const t = e.target as HTMLElement;
    if (e.button === 1 || (e.button === 0 && isBackground(s, t))) {
        const v = s.m.viewportAtom();
        s.pan = { sx: e.clientX, sy: e.clientY, ox: v.x, oy: v.y, moved: false };
        window.addEventListener("pointermove", s.panMove);
        window.addEventListener("pointerup", s.panUp, { once: true });
    }
}

// ── drag-from-bar → drop-on-canvas ──────────────────────────────

function screenToFlow(s: CanvasState, clientX: number, clientY: number) {
    const rect = s.el.getBoundingClientRect();
    const v = s.m.viewportAtom();
    return {
        x: (clientX - rect.left - v.x) / v.zoom,
        y: (clientY - rect.top - v.y) / v.zoom,
    };
}

// Only a node chip's drag is accepted here. Anything else (OS files, a
// pane or tab being moved) is left to its own handlers; the canvas used to
// show a copy cursor for files and then swallow them
// (SPEC_DRAG_AND_DROP_CONSOLIDATION_2026_09_27.md §2.1).
const isNodeDrag = (e: DragEvent) =>
    dragKind() != null || Array.from(e.dataTransfer?.types ?? []).includes("application/x-drone-kind");

function onDragOver(e: DragEvent) {
    if (!isNodeDrag(e)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
}

function onDrop(s: CanvasState, e: DragEvent) {
    if (!isNodeDrag(e)) return;
    e.preventDefault();
    const kind =
        dragKind() ??
        (e.dataTransfer?.getData("application/x-drone-kind") as BlockKind | undefined) ??
        null;
    if (!kind) return;
    const p0 = screenToFlow(s, e.clientX, e.clientY);
    // Center the node body roughly under the cursor.
    s.m.addNode(kind, { x: p0.x - TILE_W / 2, y: p0.y - 20 });
    endChipDrag("drop");
}

// Keep the model's canvas pixel size current so a chip-click can
// place a node at the visible center.
function watchCanvasSize(s: CanvasState) {
    onMount(() => {
        const sync = () => {
            const r = s.el.getBoundingClientRect();
            s.m.setCanvasSize({ w: r.width, h: r.height });
        };
        sync();
        const ro = new ResizeObserver(sync);
        ro.observe(s.el);
        // Focus the canvas on any pointer-down within it (capture phase, so
        // it runs even when a node/edge/port handler stops propagation) —
        // this is what scopes the Delete/Escape keydown to this pane.
        const focusOnDown = () => s.el.focus({ preventScroll: true });
        s.el.addEventListener("pointerdown", focusOnDown, true);
        onCleanup(() => {
            ro.disconnect();
            s.el.removeEventListener("pointerdown", focusOnDown, true);
        });
    });
}

// ── port → port connection drag ─────────────────────────────────

function onConnMove(s: CanvasState, e: PointerEvent) {
    const c = s.conn();
    if (!c) return;
    const p = screenToFlow(s, e.clientX, e.clientY);
    s.setConn({ ...c, x2: p.x, y2: p.y });
}

// Tear down a connection drag — removes BOTH window listeners (the
// pointerup is registered `once`, but an Escape-cancel resolves before
// it fires, so we must remove it explicitly) and clears the preview.
function cancelConn(s: CanvasState) {
    window.removeEventListener("pointermove", s.connMove);
    window.removeEventListener("pointerup", s.connUp);
    s.setConn(null);
}

function onConnUp(s: CanvasState, e: PointerEvent) {
    const c = s.conn();
    cancelConn(s);
    if (!c) return;
    // Drop target = whatever input port is under the cursor.
    const el = document.elementFromPoint(e.clientX, e.clientY) as HTMLElement | null;
    const port = el?.closest(".drone-port--in") as HTMLElement | null;
    if (port?.dataset.node) {
        s.m.connect({
            source: c.sourceId,
            sourceHandle: c.sourceHandle,
            target: port.dataset.node,
            targetHandle: port.dataset.handle ?? "in",
        });
    }
}

function startConn(s: CanvasState, e: PointerEvent, nodeId: string, handleId: string) {
    if (e.button !== 0) return;
    e.stopPropagation(); // don't start a node drag
    const node = s.m.draftAtom().graph.nodes.find((n) => n.id === nodeId);
    if (!node) return;
    const sp = portFlowPos(node, "out", handleId, displayPos(s.m, node));
    s.setConn({ sourceId: nodeId, sourceHandle: handleId, x1: sp.x, y1: sp.y, x2: sp.x, y2: sp.y });
    window.addEventListener("pointermove", s.connMove);
    window.addEventListener("pointerup", s.connUp, { once: true });
}

// ── keyboard: delete selection · escape cancels ─────────────────
// Bound to the canvas element (not window) and the canvas is focused
// on any pointer-down within it (capture phase, above), so Delete only
// affects the pane the user is actually interacting with — never
// another drone pane's selection in the same window.
function onKey(s: CanvasState, e: KeyboardEvent) {
    const { m } = s;
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    if (e.key === "Escape") {
        cancelConn(s);
        m.setSelected(null);
        m.setSelectedEdge(null);
        return;
    }
    if (e.key === "Delete" || e.key === "Backspace") {
        const edgeId = m.selectedEdgeAtom();
        const nodeId = m.selectedAtom();
        if (edgeId) {
            m.removeEdge(edgeId);
            e.preventDefault();
        } else if (nodeId) {
            m.removeNode(nodeId);
            e.preventDefault();
        }
    }
}

/**
 * The canvas's Auto-layout wiring: ask the worker for derived positions when the mode, the
 * graph's shape, or the wrap width's column count changes — quantized by column count, so a
 * resize inside the same count asks nothing (the worker also supersedes stale asks);
 * hysteresis and animation land with the live-reflow step. And fit the view once a fresh
 * layout for a new structure (or a switch into Auto) lands.
 *
 * The wrap width is the pane's pixel width alone — deliberately NOT divided by the graph
 * zoom. Fit-view sets that zoom from the laid-out bounds, so feeding it back into the wrap
 * width loops: fit shrinks the zoom, the wrap widens, more tiles fit per row, fit shrinks
 * again, until a long chain collapses into the single-row sliver Auto exists to prevent
 * (seen at 200% in a wide, short pane). Graph zoom (fit, pan, wheel) therefore never
 * triggers a relayout; pane resizes and pane zoom-change-driven width changes still
 * requantize by column count.
 */
/** Whether the drawn tiles reach past an edge of the canvas as it is panned and zoomed now. */
const layoutOutsideView = (s: CanvasState): boolean => {
    const box = drawnBox(s);
    const size = s.m.canvasSizeAtom();
    return box !== null && size.w > 0 && size.h > 0 && boxOutsideView(box, s.m.viewportAtom(), size);
};

const setupAutoLayoutEffects = (s: CanvasState): void => {
    const m = s.m;
    let lastLayoutKey = "";
    let prevStructureKey = "";
    let prevMode = m.layoutModeAtom();
    // The structure a fresh derived layout should fit the view to, once it lands. Keyed by
    // structure (not a consumed flag) so effect ordering cannot lose it: the fit runs when
    // derived positions are present for exactly this structure, whenever that happens.
    let fitForStructureKey = "";
    createEffect(() => {
        const mode = m.layoutModeAtom();
        const opening = m.layoutOpeningAtom();
        const graph = m.draftAtom().graph;
        const nodeIds = graph.nodes.map((n) => n.id).join(",");
        const edgeIds = graph.edges.map((e) => `${e.id}:${e.source}>${e.target}`).join(",");
        const size = m.canvasSizeAtom();
        // The opening generation separates two graphs that share ids and topology (made from
        // the same template, or the same drone opened again): the new opening still asks for
        // a layout and fits when it lands.
        const structureKey = `${opening}|${nodeIds}|${edgeIds}`;
        if (mode !== "auto") {
            lastLayoutKey = "";
            prevMode = mode;
            fitForStructureKey = "";
            return;
        }
        if (graph.nodes.length === 0 || size.w <= 0) return;
        const wrapWidth = size.w;
        const cols = columnsFor(wrapWidth, TILE_W);
        const key = `${mode}|${cols}|${structureKey}`;
        if (key === lastLayoutKey) return;
        lastLayoutKey = key;
        // Fit once the layout for a new structure (or a fresh switch into Auto) lands:
        // the engine's rows can overshoot the wrap width by its left offset, so without
        // a fit the last tile of each row sits clipped past the edge. A pure resize
        // requantize (same structure, new column count) does not refit — the person's
        // pan/zoom stands (anchoring proper lands with the live-reflow step).
        if (structureKey !== prevStructureKey || prevMode !== "auto") fitForStructureKey = structureKey;
        prevStructureKey = structureKey;
        prevMode = mode;
        m.requestAutoLayout(wrapWidth, { width: TILE_W, height: TILE_H });
    });
    createEffect(() => {
        // Read both signals before any guard: short-circuiting past them leaves this effect
        // subscribed to nothing (plain variables are not tracked) and it never runs again —
        // which is why Manual -> Auto switches in an already-mounted canvas did not fit,
        // while opening in Auto (where the layout effect set the flag first) did.
        const derived = m.derivedPositionsAtom();
        const mode = m.layoutModeAtom();
        const opening = m.layoutOpeningAtom();
        if (!derived || mode !== "auto") return;
        const graph = untrack(() => m.draftAtom().graph);
        const currentKey = `${opening}|${graph.nodes.map((n) => n.id).join(",")}|${graph.edges.map((e) => `${e.id}:${e.source}>${e.target}`).join(",")}`;
        if (fitForStructureKey && currentKey !== fitForStructureKey) return;
        // A layout that lands with tiles past an edge (steps added live, a pane narrowed to fewer columns) is framed
        // again; one that lands inside the view leaves the person's pan and zoom alone.
        if (!fitForStructureKey && !untrack(() => layoutOutsideView(s))) return;
        fitForStructureKey = "";
        fitView(s);
    });
};

const Canvas = (p: { model: DroneViewModel }): JSX.Element => {
    const s = createCanvasState(p.model);
    const m = s.m;

    onCleanup(() => {
        window.removeEventListener("pointermove", s.nodeMove);
        window.removeEventListener("pointermove", s.panMove);
    });
    watchCanvasSize(s);
    onCleanup(() => {
        window.removeEventListener("pointermove", s.connMove);
        window.removeEventListener("pointerup", s.connUp);
    });

    setupAutoLayoutEffects(s);

    return (
        <div class="drone-canvas-frame">
            <CanvasControls s={s} />
            <div
                class="drone-canvas"
                ref={(el) => (s.el = el)}
                tabindex={-1}
                onWheel={(e) => onWheel(s, e)}
                onPointerDown={(e) => onCanvasPointerDown(s, e)}
                onKeyDown={(e) => onKey(s, e)}
                onDragOver={onDragOver}
                onDrop={(e) => onDrop(s, e)}
            >
                <div class="drone-viewport" style={vpStyle(m)}>
                    <EdgesLayer model={m} conn={s.conn} />
                    <For each={m.draftAtom().graph.nodes}>{(n) => <CanvasNode s={s} n={n} />}</For>
                </div>
                <Show when={m.draftAtom().graph.nodes.length === 0}>
                    <div class="drone-canvas-hint" style={{ zoom: m.zoom() }}>
                        {t("drone.view.hint")}
                    </div>
                </Show>
            </div>
        </div>
    );
};

const EdgesLayer = (p: { model: DroneViewModel; conn: Accessor<ConnDrag | null> }): JSX.Element => (
    <svg class="drone-canvas-edges">
        <For each={p.model.draftAtom().graph.edges}>{(edge) => <DroneEdge model={p.model} edge={edge} />}</For>
        <Show when={p.conn()}>
            {(c) => <path class="drone-edge-preview" d={bezierPath(c().x1, c().y1, c().x2, c().y2)} />}
        </Show>
    </svg>
);

const DroneEdge = (p: { model: DroneViewModel; edge: FlowEdge }): JSX.Element => {
    const m = p.model;
    const edge = p.edge;
    const src = () => m.draftAtom().graph.nodes.find((n) => n.id === edge.source);
    const dst = () => m.draftAtom().graph.nodes.find((n) => n.id === edge.target);
    const d = () => {
        const a = portFlowPos(src()!, "out", edge.sourceHandle ?? "out", displayPos(m, src()!));
        const b = portFlowPos(dst()!, "in", edge.targetHandle ?? "in", displayPos(m, dst()!));
        return bezierPath(a.x, a.y, b.x, b.y);
    };
    return (
        <Show when={src() && dst()}>
            <path
                class="drone-edge-hit"
                d={d()}
                onPointerDown={(e) => {
                    e.stopPropagation();
                    m.setSelectedEdge(edge.id);
                }}
            />
            <path
                class="drone-edge"
                classList={{
                    "drone-edge--selected": m.selectedEdgeAtom() === edge.id,
                }}
                d={d()}
            />
        </Show>
    );
};

const CanvasNode = (p: { s: CanvasState; n: FlowNode }): JSX.Element => {
    const { s, n } = p;
    const m = s.m;
    const meta = blockMeta(n.data.kind as BlockKind);
    const selected = () => m.selectedAtom() === n.id;
    const runStatus = () => m.blockStatusAtom()[n.id];
    const loopIteration = () => m.loopIterationsAtom()[n.id];
    // Where the tile is drawn: its derived position in Auto, its stored one in Manual.
    const pos = () => displayPos(m, n);
    // The editor overlay's place: beside the tile, clamped into the visible canvas
    // (docked full-width at its bottom in a narrow pane) — see drone-node-editor-placement.ts.
    const editorStyle = () =>
        editorOverlayStyle({ node: pos(), tileW: TILE_W, editorW: EDITOR_W, canvas: m.canvasSizeAtom(), viewport: m.viewportAtom() });
    return (
        <div
            class="drone-node"
            classList={{
                "drone-node--selected": selected(),
            }}
            style={{
                left: `${pos().x}px`,
                top: `${pos().y}px`,
                "--block-color": meta.color,
            }}
            onPointerDown={(e) => onNodePointerDown(s, e, n)}
            onContextMenu={(e) => showCopyContextMenu(nodeCopyEntries(n), e)}
        >
            <header class="drone-node-header">
                <span class="drone-node-emoji">{meta.emoji}</span>
                <span class="drone-node-label" {...(nodeLabel(n) ? tip(meta.label, { label: true }) : {})}>
                    {nodeLabel(n) || meta.label}
                </span>
                <CloseButton
                    size="sm"
                    label={t("drone.view.removeBlock")}
                    class="drone-node-close"
                    onClick={(e) => {
                        e.stopPropagation();
                        m.removeNode(n.id);
                    }}
                />
            </header>
            <NodeStatusBadge status={runStatus()} iteration={loopIteration()} />
            <div class="drone-node-summary">{nodeSummary(n)}</div>
            <Show when={selected()}>
                <div class="drone-node-editor nowheel" style={editorStyle()} onPointerDown={(e) => e.stopPropagation()}>
                    <NodeFields model={m} node={n} />
                </div>
            </Show>
            <NodePorts s={s} n={n} />
        </div>
    );
};

const NodePorts = (p: { s: CanvasState; n: FlowNode }): JSX.Element => {
    const { s, n } = p;
    const meta = blockMeta(n.data.kind as BlockKind);
    return (
        <>
            <For each={meta.inputs}>
                {(h, i) => (
                    <div
                        class="drone-port drone-port--in nodrag"
                        data-node={n.id}
                        data-handle={h.id}
                        {...tip(`input: ${h.label}`, { label: true })}
                        style={{ top: `${portOffsetY(meta.inputs.length, i()) - 6}px` }}
                    />
                )}
            </For>
            <For each={meta.outputs}>
                {(h, i) => (
                    <div
                        class="drone-port drone-port--out nodrag"
                        data-node={n.id}
                        data-handle={h.id}
                        {...tip(`output: ${h.label}`, { label: true })}
                        style={{
                            top: `${portOffsetY(meta.outputs.length, i()) - 6}px`,
                            background:
                                h.id === "true"
                                    ? "var(--success-color)"
                                    : h.id === "false"
                                      ? "var(--secondary-text-color)"
                                      : meta.color,
                        }}
                        onPointerDown={(e) => startConn(s, e, n.id, h.id)}
                    />
                )}
            </For>
        </>
    );
};

const CanvasControls = (p: { s: CanvasState }): JSX.Element => (
    <div class="drone-controls" style={{ zoom: p.s.m.zoom() }}>
        <div class="drone-layout-controls" role="group" aria-label={t("drone.view.layoutMode")}>
            <Button
                class="drone-layout-btn"
                density="compact"
                pressed={p.s.m.layoutModeAtom() === "auto"}
                onClick={() => p.s.m.setLayoutMode("auto")}
            >
                {t("drone.view.layoutAuto")}
            </Button>
            <Button
                class="drone-layout-btn"
                density="compact"
                pressed={p.s.m.layoutModeAtom() === "manual"}
                onClick={() => p.s.m.setLayoutMode("manual")}
            >
                {t("drone.view.layoutManual")}
            </Button>
            <Show when={p.s.m.layoutModeAtom() === "manual"}>
                <Button class="drone-layout-btn" density="compact" onClick={() => p.s.m.setLayoutMode("auto")}>
                    {t("drone.view.arrangeToFit")}
                </Button>
            </Show>
            <Show when={p.s.m.layoutModeAtom() === "auto"}>
                <Button
                    class="drone-layout-btn"
                    density="compact"
                    disabled={!p.s.m.derivedPositionsAtom()}
                    onClick={() => p.s.m.tidyUpLayout()}
                >
                    {t("drone.view.tidyUp")}
                </Button>
            </Show>
        </div>
        <Button class="ui-icon-button drone-ctrl" density="compact" title={t("drone.view.zoomIn")} onClick={() => zoomByCenter(p.s, 1.2)}>
            +
        </Button>
        <Button class="ui-icon-button drone-ctrl" density="compact" title={t("drone.view.zoomOut")} onClick={() => zoomByCenter(p.s, 1 / 1.2)}>
            −
        </Button>
        <Button class="ui-icon-button drone-ctrl" density="compact" title={t("drone.view.fit")} onClick={() => fitView(p.s)}>
            ⤢
        </Button>
    </div>
);


// ── NodeFields — the selected node's parameter editing ───────────────
//
// Rendered in the editor overlay beside the node when it is selected (see
// `.drone-node-editor`), so editing never changes the node's tile footprint.
// Replaces the old right-side InspectorPanel: no more slide-over. Every
// interactive element carries class "nodrag" so interacting with a field
// never drags the node or pans/zooms the canvas.
//
// Long text fields (task, body, template) use auto-grow textareas capped
// at 5 lines. The Variables list stays inline here in PR1; a popover
// escalation for complex fields lands in PR2.

const NodeFields = (p: { model: DroneViewModel; node: FlowNode }): JSX.Element => {
    const update = (patch: Record<string, unknown>) =>
        p.model.updateNodeData(p.node.id, patch);

    return (
        <div class="drone-node-fields">
            <NodeField label={t("drone.field.label")} description={t("drone.field.labelHint")}>
                <TextInput
                    variant="plain" class="drone-input nodrag"
                    value={nodeLabel(p.node)}
                    maxLength={80}
                    onInput={(e) => update({ label: e.currentTarget.value.trim() === "" ? undefined : e.currentTarget.value })}
                    onContextMenu={showTextInputContextMenu}
                />
            </NodeField>
            <Show when={p.node.data.kind === "agent"}>
                <AgentRefEditor node={p.node} update={update} />
                <NodeField label={t("drone.field.task")} description={t("drone.field.taskHint")}>
                    <TextArea
                        variant="plain" class="drone-input drone-input--grow nodrag nowheel"
                        ref={(el) => autoGrow(el)}
                        value={(p.node.data["task"] as string) ?? ""}
                        onInput={(e) => {
                            update({ task: e.currentTarget.value });
                            autoGrow(e.currentTarget);
                        }}
                        onFocus={(e) => autoGrow(e.currentTarget)}
                        onContextMenu={showTextInputContextMenu}
                    />
                </NodeField>
                <AgentOutputField node={p.node} update={update} />
                <AgentResultPanel model={p.model} blockId={p.node.id} />
            </Show>
            <Show when={p.node.data.kind === "message"}>
                <MessageFields node={p.node} update={update} />
            </Show>
            <Show when={p.node.data.kind === "task"}>
                <TaskFields node={p.node} update={update} />
            </Show>
            <Show when={p.node.data.kind === "notify"}>
                <NotifyFields node={p.node} update={update} />
            </Show>
            <Show when={p.node.data.kind === "spawn"}>
                <SpawnFields node={p.node} update={update} />
            </Show>
            <Show when={p.node.data.kind === "app_query"}>
                <AppQueryFields node={p.node} update={update} />
            </Show>
            <Show when={p.node.data.kind === "api"}>
                <ApiFields node={p.node} update={update} />
            </Show>
            <Show when={p.node.data.kind === "condition"}>
                <NodeField label={t("drone.field.if")} description={t("drone.field.ifHint")}>
                    <TextInput
                        variant="plain" class="drone-input nodrag"
                        value={(p.node.data["expr"] as string) ?? ""}
                        onInput={(e) => update({ expr: e.currentTarget.value })}
                        onContextMenu={showTextInputContextMenu}
                    />
                </NodeField>
            </Show>
            <Show when={p.node.data.kind === "approval"}><ApprovalFields node={p.node} update={update} /></Show>
            <Show when={p.node.data.kind === "once"}>
                <NodeField label={t("drone.once.key")} description={t("drone.once.keyPlaceholder")}>
                    <TextInput variant="plain" class="drone-input nodrag" value={(p.node.data["key"] as string) ?? ""} onInput={(e) => update({ key: e.currentTarget.value })} onContextMenu={showTextInputContextMenu}/>
                </NodeField>
            </Show>
            <Show when={p.node.data.kind === "response"}>
                <NodeLongText node={p.node} update={update} label={t("drone.field.template")} key="template" description={t("drone.field.templateHint")} />
            </Show>
            <Show when={p.node.data.kind === "variables"}>
                <VariablesEditor
                    entries={
                        (p.node.data["entries"] as Array<{ name: string; value: string }>) ?? []
                    }
                    onChange={(entries) => update({ entries })}
                />
            </Show>
            <MoreFields node={p.node} update={update} />
            <TriggerRefsNote model={p.model} node={p.node} />
        </div>
    );
};

/**
 * The `{{trigger.…}}` fields a node reads, each said to be typed or outside text (a title, a log, a file name: words
 * somebody outside the person's own design wrote). The fields come from the jobs that run this drone.
 */
const TriggerRefsNote = (p: { model: DroneViewModel; node: FlowNode }): JSX.Element => {
    const refs = createMemo(() => judge(p.model.payloadSchemaAtom(), triggerPathsIn(p.node.data)));
    return (
        <Show when={refs().length > 0}>
            <div class="drone-trigger-refs nodrag" data-testid="drone-trigger-refs">
                <For each={refs()}>
                    {(r) => (
                        <span class="drone-trigger-ref" classList={{ "drone-trigger-ref--outside": r.outside }}>
                            {describeRef(r)}
                        </span>
                    )}
                </For>
            </div>
        </Show>
    );
};

/** The API block's fields: the method, the URL and the request body. */
const ApiFields = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => {
    const update = p.update;
    return (
        <>
            <NodeField label={t("drone.field.method")}>
                <NodeSelect
                    
                    value={(p.node.data["method"] as string) ?? "GET"}
                    onChange={(e) => update({ method: e.currentTarget.value })}
                >
                    <option>GET</option>
                    <option>POST</option>
                    <option>PUT</option>
                    <option>PATCH</option>
                    <option>DELETE</option>
                </NodeSelect>
            </NodeField>
            <NodeField label={t("drone.field.url")} description={t("drone.field.urlHint")}>
                <TextInput
                    variant="plain" class="drone-input nodrag"
                    value={(p.node.data["url"] as string) ?? ""}
                    onInput={(e) => update({ url: e.currentTarget.value })}
                    onContextMenu={showTextInputContextMenu}
                />
            </NodeField>
            <GithubPresetPicker node={p.node} update={update} />
            <ApiAuthFieldsView node={p.node} update={update} />
            <NodeField label={t("drone.field.body")} description={t("drone.field.bodyHint")}>
                <TextArea
                    variant="plain" class="drone-input drone-input--grow nodrag nowheel"
                    ref={(el) => autoGrow(el)}
                    value={(p.node.data["body"] as string) ?? ""}
                    onInput={(e) => {
                        update({ body: e.currentTarget.value });
                        autoGrow(e.currentTarget);
                    }}
                    onFocus={(e) => autoGrow(e.currentTarget)}
                    onContextMenu={showTextInputContextMenu}
                />
            </NodeField>
        </>
    );
};

/**
 * Fills the API block for a common GitHub read or write (github-presets.ts): the person gives the repository
 * once and picks what to do, and the method, URL, headers and body are set. The node stays an ordinary API node.
 */
const GithubPresetPicker = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => {
    const [repo, setRepo] = createSignal(githubRepoOf((p.node.data["url"] as string) ?? ""));
    const [picked, setPicked] = createSignal<GithubPreset | undefined>();
    const [problem, setProblem] = createSignal("");
    const choose = (id: string) => {
        const preset = githubPresetById(id);
        if (!preset) return;
        const patch = githubPresetPatch(preset, repo());
        if (!patch) {
            setProblem(PRESET_TEXT.needRepo);
            return;
        }
        setProblem("");
        setPicked(preset);
        p.update(patch);
    };
    return (
        <>
            <NodeField label={PRESET_TEXT.repoLabel} description={PRESET_TEXT.repoPlaceholder}>
                <TextInput
                    variant="plain" class="drone-input nodrag"
                    value={repo()}
                    onInput={(e) => setRepo(e.currentTarget.value)}
                    onContextMenu={showTextInputContextMenu}
                />
            </NodeField>
            <NodeField label={PRESET_TEXT.presetLabel}>
                <NodeSelect
                    
                    value=""
                    onChange={(e) => {
                        choose(e.currentTarget.value);
                        e.currentTarget.value = "";
                    }}
                >
                    <option value="">{PRESET_TEXT.fill}</option>
                    <For each={GITHUB_PRESETS}>{(g) => <option value={g.id}>{presetOptionLabel(g)}</option>}</For>
                </NodeSelect>
            </NodeField>
            <Show when={problem()}>
                <div class="drone-field-note drone-field-note--error">{problem()}</div>
            </Show>
            <Show when={picked()}>
                {(g) => (
                    <div class="drone-field-note">
                        {g().writes ? PRESET_TEXT.writesNote : ""}
                        {g().hint}
                    </div>
                )}
            </Show>
        </>
    );
};

/**
 * The API block's Vault credential: the entry and the header it goes in. The first call asks the person in
 * AgentMux; the value is never shown here or kept in the drone. The site must be written out in the URL.
 */
const ApiAuthFieldsView = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => {
    const fields = () => apiAuthFields(p.node.data);
    const write = (patch: Partial<ApiAuthFields>) => p.update(apiAuthPatch({ ...fields(), ...patch }));
    return (
        <>
            <NodeField label={t("drone.field.vaultEntry")} description={t("drone.field.vaultEntryHint")}>
                <TextInput
                    variant="plain" class="drone-input nodrag"
                    value={fields().vault}
                    onInput={(e) => write({ vault: e.currentTarget.value })}
                    onContextMenu={showTextInputContextMenu}
                />
            </NodeField>
            <Show when={fields().vault.trim() !== ""}>
                <NodeField label={t("drone.field.sendAs")}>
                    <NodeSelect
                        
                        value={fields().how}
                        onChange={(e) => write({ how: e.currentTarget.value as ApiAuthHow })}
                    >
                        <option value="bearer">Authorization: Bearer</option>
                        <option value="header">{t("drone.field.aHeader")}</option>
                    </NodeSelect>
                </NodeField>
                <Show when={fields().how === "header"}>
                    <NodeField label={t("drone.field.header")} description={t("drone.field.headerHint")}>
                        <TextInput
                            variant="plain" class="drone-input nodrag"
                            value={fields().header}
                            onInput={(e) => write({ header: e.currentTarget.value })}
                            onContextMenu={showTextInputContextMenu}
                        />
                    </NodeField>
                </Show>
            </Show>
        </>
    );
};

/** A single-line text field of a node, written to `key` as it is typed. */
const NodeText = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void; label: string; key: string; description: string }): JSX.Element => (
    <NodeField label={p.label} description={p.description}>
        <TextInput
            variant="plain" class="drone-input nodrag"
            value={(p.node.data[p.key] as string) ?? ""}
            onInput={(e) => p.update({ [p.key]: e.currentTarget.value })}
            onContextMenu={showTextInputContextMenu}
        />
    </NodeField>
);

/** A field that names one of the person's agents: a text box that suggests them as the person types. */
const NodeAgent = (p: {
    node: FlowNode;
    update: (patch: Record<string, unknown>) => void;
    label: string;
    key: string;
    description: string;
    writes?: "slug" | "name";
}): JSX.Element => (
    <NodeField label={p.label} description={p.description}>
        <AgentPicker
            value={(p.node.data[p.key] as string) ?? ""}
            onChange={(v) => p.update({ [p.key]: v })}
            writes={p.writes ?? "slug"}
            onContextMenu={showTextInputContextMenu}
        />
    </NodeField>
);

/** A multi-line text field of a node, written to `key` as it is typed. */
const NodeLongText = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void; label: string; key: string; description: string }): JSX.Element => (
    <NodeField label={p.label} description={p.description}>
        <TextArea
            variant="plain" class="drone-input drone-input--grow nodrag nowheel"
            ref={(el) => autoGrow(el)}
            value={(p.node.data[p.key] as string) ?? ""}
            onInput={(e) => {
                p.update({ [p.key]: e.currentTarget.value });
                autoGrow(e.currentTarget);
            }}
            onFocus={(e) => autoGrow(e.currentTarget)}
            onContextMenu={showTextInputContextMenu}
        />
    </NodeField>
);

/** The Message block's fields: who gets it, and the text. */
const MessageFields = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => (
    <>
        <NodeAgent node={p.node} update={p.update} label={t("drone.field.to")} key="to" description={t("drone.field.toHint")} />
        <NodeLongText node={p.node} update={p.update} label={t("drone.field.message")} key="body" description={t("drone.field.messageHint")} />
    </>
);

/** The Task block's fields: the title, the text, who it is for, and the key that makes it one task per incident. */
const TaskFields = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => (
    <>
        <NodeText node={p.node} update={p.update} label={t("drone.field.title")} key="title" description={t("drone.field.taskTitleHint")} />
        <NodeLongText node={p.node} update={p.update} label={t("drone.field.text")} key="body" description={t("drone.field.taskTextHint")} />
        <NodeAgent node={p.node} update={p.update} label={t("drone.field.for")} key="target" description={t("drone.field.forHint")} />
        <NodeText node={p.node} update={p.update} label={t("drone.field.key")} key="dedupe" description={t("drone.field.keyHint")} />
        <NodeText node={p.node} update={p.update} label={t("drone.node.noteTask")} key="note_task" description={t("drone.node.noteTaskHint")} />
        <NodeLongText node={p.node} update={p.update} label={t("drone.node.note")} key="note" description={t("drone.node.noteHint")} />
    </>
);

/** The Spawn block's fields: whose worker it is, the brief, and the model and account it runs on. */
const SpawnFields = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => (
    <>
        <NodeAgent node={p.node} update={p.update} label={t("drone.field.leader")} key="leader" description={t("drone.field.leaderHint")} />
        <NodeLongText node={p.node} update={p.update} label={t("drone.field.brief")} key="brief" description={t("drone.field.briefHint")} />
        <NodeText node={p.node} update={p.update} label={t("drone.field.model")} key="model" description={t("drone.field.ownHint")} />
        <NodeText node={p.node} update={p.update} label={t("drone.field.account")} key="account" description={t("drone.field.ownHint")} />
    </>
);

/** The App query block's fields: what to read, and the filters that query takes. */
const AppQueryFields = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => {
    const query = () => (p.node.data["query"] as string) || "muxbus";
    return (
        <>
            <NodeField label={t("drone.field.query")}>
                <NodeSelect
                    
                    value={query()}
                    onChange={(e) => p.update({ query: e.currentTarget.value })}
                >
                    <option value="muxbus">MuxBus</option>
                    <option value="agents">{t("drone.query.agents")}</option>
                    <option value="agent">{t("drone.query.agent")}</option>
                    <option value="tasks">{t("drone.query.tasks")}</option>
                    <option value="lan_peers">{t("drone.query.lanPeers")}</option>
                    <option value="jobs">{t("drone.query.jobs")}</option>
                    <option value="memory">{t("drone.node.queryMemory")}</option>
                    <option value="presence">{t("drone.node.queryPresence")}</option>
                </NodeSelect>
            </NodeField>
            <Show when={query() === "agent"}>
                <NodeAgent node={p.node} update={p.update} label={t("drone.field.agent")} key="agent" description={t("drone.field.agentHint")} />
            </Show>
            <Show when={query() === "tasks"}>
                <NodeText node={p.node} update={p.update} label={t("drone.field.holder")} key="holder" description={t("drone.field.holderHint")} />
                <NodeText node={p.node} update={p.update} label={t("drone.field.state")} key="state" description={t("drone.field.stateHint")} />
                <NodeText node={p.node} update={p.update} label={t("drone.field.prLink")} key="pr" description={t("drone.field.prLinkHint")} />
            </Show>
            <Show when={query() === "jobs"}>
                <NodeText node={p.node} update={p.update} label={t("drone.field.job")} key="job" description={t("drone.field.jobHint")} />
            </Show>
            <Show when={query() === "memory"}>
                <NodeText node={p.node} update={p.update} label={t("drone.node.memoryEntry")} key="entry" description={t("drone.node.memoryEntryHint")} />
                <NodeText node={p.node} update={p.update} label={t("drone.node.memoryChars")} key="max_chars" description={t("drone.node.memoryCharsHint")} />
            </Show>
            <Show when={query() === "presence"}>
                <NodeText node={p.node} update={p.update} label={t("drone.node.presenceRepo")} key="repo" description={t("drone.node.presenceRepoHint")} />
                <NodeText node={p.node} update={p.update} label={t("drone.node.presencePath")} key="path" description={t("drone.node.presencePathHint")} />
                <NodeText node={p.node} update={p.update} label={t("drone.node.presenceBranch")} key="branch" description={t("drone.node.presenceBranchHint")} />
            </Show>
        </>
    );
};

/** The Notify block's fields: the heading (the graph's own words) and the text. */
const NotifyFields = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => (
    <>
        <NodeText node={p.node} update={p.update} label={t("drone.field.title")} key="title" description={t("drone.field.notifyTitleHint")} />
        <NodeLongText node={p.node} update={p.update} label={t("drone.field.text")} key="body" description={t("drone.field.notifyTextHint")} />
    </>
);

/**
 * A compact row rendered inside a node: a text control shows the heading as its ghost text, any other control keeps the
 * heading beside it, and the example or note (`description`) is an instant hover. `nodrag` keeps a press on the row, or on
 * its info mark, from dragging the node.
 */
const NodeField = (p: { label: string; description?: string; children: JSX.Element }): JSX.Element => (
    <Field class="drone-node-field nodrag" layout="compact" label={p.label} description={p.description}>
        {p.children}
    </Field>
);

/** A node row's native select: named by the row's heading (the compact Field points its label at this id). */
const NodeSelect = (p: JSX.SelectHTMLAttributes<HTMLSelectElement>): JSX.Element => {
    const field = useField();
    return <select class="drone-input nodrag" id={field?.id} aria-describedby={field?.describedBy()} {...p} />;
};

/** Auto-grow a textarea up to a CSS max-height cap. */
function autoGrow(el: HTMLTextAreaElement): void {
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
}


const VariablesEditor = (p: {
    entries: Array<{ name: string; value: string }>;
    onChange: (next: Array<{ name: string; value: string }>) => void;
}): JSX.Element => {
    const update = (i: number, patch: Partial<{ name: string; value: string }>) => {
        p.onChange(p.entries.map((e, idx) => (idx === i ? { ...e, ...patch } : e)));
    };
    return (
        <div class="drone-vars">
            <For each={p.entries}>
                {(entry, i) => (
                    <div class="drone-vars-row">
                        <TextInput
                            variant="plain" class="drone-input nodrag"
                            value={entry.name}
                            onInput={(e) => update(i(), { name: e.currentTarget.value })}
                            onContextMenu={showTextInputContextMenu}
                            placeholder={t("drone.view.varName")}
                        />
                        <TextInput
                            variant="plain" class="drone-input nodrag"
                            value={entry.value}
                            onInput={(e) => update(i(), { value: e.currentTarget.value })}
                            onContextMenu={showTextInputContextMenu}
                            placeholder={t("drone.view.varValue")}
                        />
                        <CloseButton
                            size="sm"
                            label={t("drone.view.removeVar")}
                            class="drone-btn drone-btn--small nodrag"
                            onClick={() => p.onChange(p.entries.filter((_, idx) => idx !== i()))}
                        />
                    </div>
                )}
            </For>
            <Button
                density="compact"
                class="drone-btn drone-btn--small nodrag"
                onClick={(e) => {
                    const list = e.currentTarget.parentElement;
                    p.onChange([...p.entries, { name: "", value: "" }]);
                    focusWhenRendered(() => list?.querySelector<HTMLInputElement>(".drone-vars-row:last-of-type input"));
                }}
            >
                {t("drone.view.add")}
            </Button>
        </div>
    );
};

// ── AgentRef editor ───────────────────────────────────────────────────
//
// PR 3 of Phase 1.5 (closes #835). Replaces the prior single
// `forge_agent_id` text field with Memory / instance-name pickers backed
// by the launch-modal RPCs. The Identity picker that originally shipped
// here was removed in Phase 4b of SPEC_PRESET_TO_BUNDLE_REFACTOR_2026_07_02.md
// — the drone runner never read `agent_ref.identityId` for credential
// injection, so the control was already inert; `identityId` is still
// carried in `AgentRefShape`/`readAgentRef` below but has no picker UI.



/**
 * The Agent block's reply fields (`output_schema`): the few short fields the reply must carry, so the next node reads
 * `{{<id>.output.<field>}}`. Typed as JSON; it is kept on the node only while it parses to an object, and left empty it
 * clears it. The text is the person's own until they leave, so it is not rewritten as they type.
 */
const AgentOutputField = (p: { node: FlowNode; update: (patch: Record<string, unknown>) => void }): JSX.Element => {
    const declared = p.node.data["output_schema"];
    const [text, setText] = createSignal(declared && typeof declared === "object" ? JSON.stringify(declared) : "");
    const [problem, setProblem] = createSignal("");
    const onText = (value: string) => {
        setText(value);
        if (!value.trim()) {
            setProblem("");
            p.update({ output_schema: null });
            return;
        }
        try {
            const parsed: unknown = JSON.parse(value);
            if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
                setProblem("");
                p.update({ output_schema: parsed });
            } else {
                setProblem(t("drone.view.schemaObject"));
            }
        } catch {
            setProblem(t("drone.view.schemaInvalid"));
        }
    };
    return (
        <NodeField label={t("drone.field.replyFields")} description={t("drone.field.replyFieldsHint")}>
            <TextArea
                variant="plain" class="drone-input drone-input--grow nodrag nowheel"
                ref={(el) => autoGrow(el)}
                value={text()}
                onInput={(e) => {
                    onText(e.currentTarget.value);
                    autoGrow(e.currentTarget);
                }}
                onFocus={(e) => autoGrow(e.currentTarget)}
                onContextMenu={showTextInputContextMenu}
            />
            <Show when={problem()}>
                <span class="drone-node-field-note">{problem()}</span>
            </Show>
        </NodeField>
    );
};

const AgentRefEditor = (p: {
    node: FlowNode;
    update: (patch: Record<string, unknown>) => void;
}): JSX.Element => {
    const [bundles] = createResource(() =>
        RpcApi.ListBundlesCommand(TabRpcClient, {}).catch(() => [] as Bundle[]),
    );
    const ref = () => readAgentRef(p.node);
    const setRef = (patch: Partial<AgentRefShape>) =>
        p.update({ agent_ref: { ...ref(), ...patch } });

    return (
        <>
            <NodeField label={t("drone.field.bundle")}>
                <NodeSelect
                    
                    value={ref().memoryId}
                    onChange={(e) => setRef({ memoryId: e.currentTarget.value })}
                >
                    <option value="">{t("drone.field.blank")}</option>
                    {/* is_system entries are AgentMux-controlled workspace policy,
                        not a selectable per-agent bundle (reagent P1, PR #2782). */}
                    <For each={(bundles() ?? []).filter((m) => !m.is_blank && !m.is_system)}>
                        {(memory) => <option value={memory.id}>{memory.name}</option>}
                    </For>
                </NodeSelect>
            </NodeField>
            <NodeField label={t("drone.field.instance")} description={t("drone.field.instanceHint")}>
                <AgentPicker
                    value={ref().instanceName}
                    onChange={(v) => setRef({ instanceName: v })}
                    writes="name"
                    onContextMenu={showTextInputContextMenu}
                />
            </NodeField>
        </>
    );
};

// ── Agent result panel ────────────────────────────────────────────────
//
// Shows the most recent run's BlockDone output for the selected Agent
// block. Subscribed via the model (`dronerun:<id>` events → §5.2).
// Phase 1.5 ships final-result rendering only; hover-expand tool stream
// is deferred to Phase 2 polish.

const AgentResultPanel = (p: {
    model: DroneViewModel;
    blockId: string;
}): JSX.Element => {
    const result = () => p.model.blockResultAtom(p.blockId);
    return (
        <Show when={result()}>
            {(r) => (
                <div class="drone-agent-result">
                    <div class="drone-agent-result-label">{t("drone.view.lastRun")}</div>
                    <Show
                        when={r().error}
                        fallback={
                            <>
                                <pre class="drone-agent-result-text">{r().response}</pre>
                                <Show when={r().costUsd != null}>
                                    <div class="drone-agent-result-cost">
                                        ${r().costUsd!.toFixed(4)}
                                    </div>
                                </Show>
                            </>
                        }
                    >
                        <pre class="drone-agent-result-error">{r().error}</pre>
                    </Show>
                </div>
            )}
        </Show>
    );
};

// ── Run panel ─────────────────────────────────────────────────────────

const RunPanel = (p: { model: DroneViewModel }): JSX.Element => {
    const m = p.model;
    // Bottom overlay drawer — only present when there's something to
    // show, so the empty canvas stays clean.
    return (
        <Show when={m.runsAtom().length > 0 || m.activeRunIdAtom()}>
            <footer class="drone-runpanel" style={{ zoom: m.zoom() }}>
                <div class="drone-runpanel-title">
                    {t("drone.view.runs")}
                    <Show when={m.activeRunIdAtom()}>
                        <span class="drone-runpanel-active">
                            {t("drone.view.active", { id: m.activeRunIdAtom()?.slice(0, 8) ?? "" })}
                        </span>
                    </Show>
                </div>
                <div class="drone-runpanel-list">
                    <Show
                        when={m.runsAtom().length > 0}
                        fallback={<div class="drone-runpanel-empty">{t("drone.view.noRuns")}</div>}
                    >
                        <For each={m.runsAtom()}>
                            {(r) => (
                                <div
                                    class="drone-runpanel-row"
                                    classList={{
                                        "drone-runpanel-row--ok": r.status === "done",
                                        "drone-runpanel-row--err": r.status === "failed",
                                    }}
                                    onContextMenu={(e) => showCopyContextMenu(runCopyEntries(r), e)}
                                >
                                    <span class="drone-runpanel-status">{r.status}</span>
                                    <span class="drone-runpanel-id">{r.id.slice(0, 8)}</span>
                                    <span class="drone-runpanel-output">
                                        {r.error ? r.error : r.output}
                                    </span>
                                </div>
                            )}
                        </For>
                    </Show>
                </div>
            </footer>
        </Show>
    );
};
