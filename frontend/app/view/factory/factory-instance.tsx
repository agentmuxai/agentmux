// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §4): one factory's flow as a graph, its stages with
// the checkpoints between them, and a detail panel for the selected checkpoint. It shows factories only (factory-list.ts) and
// no Kanban tasks; it links to the factory's board (factory-board-link.tsx). A factory
// can be made here from a template and run, and its change history shows beside the graph
// (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.2, §3.4).

import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show, untrack, type Accessor } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button, CloseButton, IconButton, Select } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import english from "@/app/i18n/locales/en.json";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { openDestination } from "@/app/deeplinks/open";
import { infoOf } from "../kanban/kanban-boards";
import { stagesOfBoard } from "../kanban/kanban-stages";
import type { KanbanBoardInfo, KanbanFactoryGraph } from "../kanban/kanban-types";

import { polylinePathD } from "../drone/drone-canvas-helpers";
import { pointsBox } from "../drone/drone-fit";
import type { LayoutGraphInput, LayoutGraphResult, LayoutPoint } from "../drone/drone-layout";
import { layoutGraphInWorker } from "../drone/drone-layout-runner";
import {
    DEFAULT_FACTORY_GRAPH,
    FACTORY_TILE,
    factoryFallbackLayout,
    factoryFitScale,
    factoryFlowEdges,
    factoryFlowItems,
    factoryModel,
    factoryPlanGraph,
    factoryWrapWidth,
    type FactoryFlowItem,
    type FactoryGate,
    type FactoryNode,
    type FactoryPlanGate,
} from "./factory-graph";
import { FactoryBoardLink } from "./factory-board-link";
import { FactoryLedgerList, FactoryNewPanel, type FactoryLedgerData } from "./factory-templates";
import { useFactories, type Factories } from "./factory-list";
import { FactoryRunSlot, useFactoryRun } from "./factory-run";
import { FactoryOfferReach } from "./factory-offer";

import "./factory.scss";

/** The width at or under which the graph reflows to a vertical pipeline (§4.4). */
const FACTORY_NARROW_PX = 720;

type Selection = { kind: "node"; id: string } | { kind: "gate"; id: string };

/** Who attests a stored-graph gate, in generic words (the software gates have their own translated "who"). */
function gateWhoWords(who: string): string {
    if (who === "person") return t("factory.gateWho.person");
    if (who === "computed") return t("factory.gateWho.computed");
    return t("factory.gateWho.agent");
}

/**
 * A gate's name and rule. The built-in software gates keep their translations; a gate from a stored factory's graph (another
 * template's gates have no `factory.gate.<id>.*` keys) speaks in its own label and who/needs/resets_on instead of showing raw
 * keys. A gate with neither words nor who/needs of its own uses the graph's label and no rule.
 */
function gateWords(gate: FactoryGate): { label: string; rule: string } {
    if (`factory.gate.${gate.id}.label` in english) {
        return { label: t(`factory.gate.${gate.id}.label`), rule: t(`factory.gate.${gate.id}.rule`) };
    }
    if (!gate.who && !gate.needs) return { label: gate.label || gate.id, rule: "" };
    const needs = gate.needs === "computed" ? t("factory.gateNeeds.computed") : t("factory.gateNeeds.marks");
    const resets = gate.resetsOn === "new_head" ? ` · ${t("factory.gateResets.newHead")}` : "";
    return { label: gate.label || gate.id, rule: `${gateWhoWords(gate.who)} · ${needs}${resets}` };
}

/** One stage of the graph: its name. Only a stage that a Drone automates opens anything, so only that one is a button. */
function FactoryNodeButton(props: { node: FactoryNode; selected: boolean; onPick: (id: string) => void }) {
    return (
        <Show
            when={props.node.drone}
            fallback={
                <div class="factory-node" data-factory-node={props.node.id}>
                    <span class="factory-node__name">{props.node.stage.name}</span>
                </div>
            }
        >
            <Button
                density="compact"
                tone="quiet"
                pressed={props.selected}
                class="factory-node factory-node--opens"
                data-factory-node={props.node.id}
                onClick={() => props.onPick(props.node.id)}
            >
                <span class="factory-node__name">{props.node.stage.name}</span>
            </Button>
        </Show>
    );
}

/** One gate of the graph, drawn as a gate button with its name. */
function FactoryGateButton(props: { gate: FactoryGate; selected: boolean; onPick: (id: string) => void }) {
    const words = gateWords(props.gate);
    return (
        <Button
            density="compact"
            tone="quiet"
            pressed={props.selected}
            class="factory-gate"
            data-factory-gate={props.gate.id}
            {...tip(words.rule)}
            onClick={() => props.onPick(props.gate.id)}
        >
            <span class="factory-gate__diamond" aria-hidden="true">
                ◆
            </span>
            <span class="factory-gate__label">{words.label}</span>
        </Button>
    );
}

/** The factory picker, the "New factory" entry, the shown factory's board, and the graph zoom controls (hidden in a narrow pane, where the graph reflows instead) (§4.4). */
function FactoryToolbar(props: {
    boards: KanbanBoardInfo[];
    slug: string | null;
    narrow: boolean;
    zoom: number;
    onBoard: (slug: string) => void;
    onZoom: (zoom: number) => void;
    onNewFactory: () => void;
    /** Present when the factory shown can be run. */
    onRun?: () => void;
    onBoardRefused: (why: string) => void;
}) {
    const shown = () => infoOf(props.boards, props.slug ?? "");
    return (
        <div class="factory-toolbar">
            <span class="factory-toolbar__label" aria-hidden="true">
                {t("factory.board")}
            </span>
            <Select
                density="compact"
                ariaLabel={t("factory.board")}
                value={props.slug ?? ""}
                onChange={(next) => props.onBoard(next)}
                options={props.boards.map((b) => ({ value: b.slug, label: b.name }))}
            />
            <Button density="compact" tone="quiet" icon="plus" onClick={() => props.onNewFactory()}>
                {t("factory.newFactory")}
            </Button>
            <Show when={props.onRun}>
                <Button density="compact" tone="accent" onClick={() => props.onRun?.()}>
                    {t("factory.run.button")}
                </Button>
            </Show>
            <Show when={shown()}>{(board) => <FactoryBoardLink board={board()} onRefused={props.onBoardRefused} />}</Show>
            <Show when={!props.narrow}>
                <span class="factory-zoom">
                    <IconButton icon="minus" label={t("factory.zoomOut")} onClick={() => props.onZoom(Math.max(0.5, props.zoom - 0.25))} />
                    <Button density="compact" tone="quiet" onClick={() => props.onZoom(1)}>
                        {props.zoom === 1 ? t("factory.zoomFit") : `${t("factory.zoomFit")} · ${Math.round(props.zoom * 100)}%`}
                    </Button>
                    <IconButton icon="plus" label={t("factory.zoomIn")} onClick={() => props.onZoom(Math.min(2, props.zoom + 0.25))} />
                </span>
            </Show>
        </div>
    );
}

/** What the canvas draws: tile positions (shifted so bends sit inside the stage), its size, and the bends. */
interface DrawnFactoryGraph {
    positions: Record<string, LayoutPoint>;
    width: number;
    height: number;
    bends: Record<string, LayoutPoint[]> | null;
}

/**
 * The flow's layout: the shared wrapping engine's positions and bends for the
 * current sequence at the container's column count, re-asked only when that
 * count or the sequence changes (the worker supersedes a stale ask). Until
 * the worker answers — or if it fails — the fallback wrap stands, in the same
 * shape. Bend extents past the tiles (the row-turn gutter) shift everything
 * right/down so the stage box always contains the whole drawing.
 */
function useFactoryGraphLayout(
    items: Accessor<FactoryFlowItem[]>,
    edges: Accessor<LayoutGraphInput["edges"]>,
    width: Accessor<number>,
    scope: Accessor<string>,
): Accessor<DrawnFactoryGraph> {
    const [laid, setLaid] = createSignal<LayoutGraphResult | null>(null);
    let lastKey = "";
    createEffect(() => {
        const seq = items();
        const w = width();
        if (seq.length === 0 || w <= 0) return;
        const wrapWidth = factoryWrapWidth(w);
        const key = `${wrapWidth}|${seq.map((i) => i.key).join(",")}`;
        if (key === lastKey) return;
        lastKey = key;
        void layoutGraphInWorker({ nodes: seq.map((i) => ({ id: i.key })), edges: edges(), tile: FACTORY_TILE, wrapWidth }, scope()).then((res) => {
            if (res) setLaid(res);
        });
    });
    return createMemo(() => {
        const seq = items();
        const res = laid();
        const base =
            res && seq.every((i) => res.positions[i.key])
                ? { positions: res.positions, width: res.width, height: res.height, bends: res.bends }
                : { ...factoryFallbackLayout(seq, factoryWrapWidth(width())), bends: null };
        const box = base.bends ? pointsBox(Object.values(base.bends).flat()) : null;
        const offX = box ? Math.max(0, -box.minX) : 0;
        const offY = box ? Math.max(0, -box.minY) : 0;
        if (!box || (offX === 0 && offY === 0 && box.maxX <= base.width && box.maxY <= base.height)) return base;
        const shift = (p: LayoutPoint): LayoutPoint => ({ x: p.x + offX, y: p.y + offY });
        return {
            positions: Object.fromEntries(Object.entries(base.positions).map(([id, p]) => [id, shift(p)])),
            width: Math.max(base.width, box.maxX) + offX,
            height: Math.max(base.height, box.maxY) + offY,
            bends: base.bends ? Object.fromEntries(Object.entries(base.bends).map(([id, pts]) => [id, pts.map(shift)])) : null,
        };
    });
}

/**
 * The graph itself (§4.2): the main chain in graph order with gates as tiles after their node,
 * laid out by the shared wrapping engine — stages wrap into rows when the pane is wide and fall
 * to one column when narrow (§9 of the layout report), instead of shrinking to unreadable.
 * A lone Needs stage is drawn apart below the canvas, as before (§1.1).
 */
export function FactoryGraph(props: {
    chain: FactoryNode[];
    gates: FactoryGate[];
    needs: FactoryNode | null;
    narrow: boolean;
    zoom: number;
    blockId: string;
    selected: Selection | null;
    onPickNode: (id: string) => void;
    onPickGate: (id: string) => void;
}) {
    const items = createMemo(() => factoryFlowItems(props.chain, props.gates));
    const edges = createMemo(() => factoryFlowEdges(items()));
    const nodeById = createMemo(() => new Map(props.chain.map((n) => [n.id, n] as const)));
    const gateById = createMemo(() => new Map(props.gates.map((g) => [g.id, g] as const)));
    const [width, setWidth] = createSignal(0);
    const drawn = useFactoryGraphLayout(items, edges, width, () => `factory:${props.blockId}`);
    let rootEl: HTMLDivElement | undefined;
    onMount(() => {
        if (!rootEl || typeof ResizeObserver === "undefined") return;
        const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
        observer.observe(rootEl);
        onCleanup(() => observer.disconnect());
    });
    const edgeD = (edge: LayoutGraphInput["edges"][number]): string => {
        const d = drawn();
        const a = d.positions[edge.source];
        const b = d.positions[edge.target];
        if (!a || !b) return "";
        const bends = d.bends?.[edge.id];
        if (bends && bends.length >= 2) return polylinePathD(bends);
        // No bends yet (fallback) or a loop edge the engine held back: a straight port-to-port line.
        return polylinePathD([
            { x: a.x + FACTORY_TILE.width, y: a.y + FACTORY_TILE.height / 2 },
            { x: b.x, y: b.y + FACTORY_TILE.height / 2 },
        ]);
    };
    const tile = (item: FactoryFlowItem) => {
        const pos = drawn().positions[item.key];
        return pos ? { left: `${pos.x}px`, top: `${pos.y}px` } : undefined;
    };
    return (
        <div class="factory-graph" classList={{ "factory-graph--narrow": props.narrow }} aria-label={t("factory.graphLabel")} ref={(el) => (rootEl = el)}>
            <div class="factory-graph__canvas" style={props.narrow ? undefined : { zoom: props.zoom }}>
                <div class="factory-graph__stage" style={{ width: `${drawn().width}px`, height: `${drawn().height}px`, zoom: factoryFitScale(width(), drawn().width) }}>
                    <svg class="factory-graph__edges" width={drawn().width} height={drawn().height} aria-hidden="true">
                        <For each={edges()}>{(edge) => <path class="factory-edge" d={edgeD(edge)} />}</For>
                    </svg>
                    <For each={items()}>
                        {(item) => (
                            <div class="factory-graph__tile" style={tile(item)}>
                                {item.kind === "node" ? (
                                    <FactoryNodeButton
                                        node={nodeById().get(item.id)!}
                                        selected={props.selected?.kind === "node" && props.selected.id === item.id}
                                        onPick={props.onPickNode}
                                    />
                                ) : (
                                    <FactoryGateButton gate={gateById().get(item.id)!} selected={props.selected?.kind === "gate" && props.selected.id === item.id} onPick={props.onPickGate} />
                                )}
                            </div>
                        )}
                    </For>
                </div>
                <Show when={props.needs}>
                    {(node) => (
                        <span class="factory-needs">
                            <FactoryNodeButton node={node()} selected={props.selected?.kind === "node" && props.selected.id === node().id} onPick={props.onPickNode} />
                        </span>
                    )}
                </Show>
            </div>
        </div>
    );
}

/** The detail panel: a checkpoint's name and rule, or the Drone of a stage that has one (§4.2). Exported for its render test. */
export function FactoryDetail(props: { node: FactoryNode | null; gate: FactoryGate | null; onOpenDrone: (droneId: string) => void }) {
    return (
        <aside class="factory-detail" aria-label={t("factory.detailLabel")}>
            <Show when={props.node}>
                {(node) => (
                    <>
                        <h3>{node().stage.name}</h3>
                        <Show when={node().drone}>
                            {(drone) => (
                                <Button density="compact" tone="quiet" onClick={() => props.onOpenDrone(drone())}>
                                    {t("factory.openDrone")}
                                </Button>
                            )}
                        </Show>
                    </>
                )}
            </Show>
            <Show when={props.gate}>
                {(gate) => {
                    // A memo, not a plain capture: this Show keeps its children across gate-to-gate changes, so the words must re-derive.
                    const words = createMemo(() => gateWords(gate()));
                    return (
                        <>
                            <h3>{words().label}</h3>
                            <Show when={words().rule}>
                                <p>{words().rule}</p>
                            </Show>
                        </>
                    );
                }}
            </Show>
        </aside>
    );
}

/**
 * Whether the pane is at or under the narrow width, followed as it resizes. The observer attaches
 * from an effect on the container element signal, not on mount: a pane that renders after mount
 * (tab switch, reopen) has no element at mount time, and a one-shot read there left some panes
 * with the observer never attached and the narrow flag stuck off.
 */
export function useFactoryNarrow(container: Accessor<HTMLDivElement | undefined>, setNarrow: (narrow: boolean) => void): void {
    createEffect(() => {
        const el = container();
        if (!el || typeof ResizeObserver === "undefined") return;
        const observer = new ResizeObserver(([entry]) => setNarrow(entry.contentRect.width <= FACTORY_NARROW_PX));
        observer.observe(el);
        onCleanup(() => observer.disconnect());
    });
}

/**
 * The graph of the factory shown: its own checkpoints, read again when the factory's revision moves, and the built-in ones
 * only when its plan cannot be read. Null until that is known, and with no factory.
 */
function useFactoryPlanGraph(
    ctx: PaneTabHostContext,
    slug: () => string | null,
    ledger: () => FactoryLedgerData | null
): Accessor<KanbanFactoryGraph | null> {
    const [plan, setPlan] = createSignal<{ board: string; graph: KanbanFactoryGraph } | null>(null);
    const key = createMemo(() => {
        const board = slug();
        const data = ledger();
        return board ? `${board}\n${data?.board.slug === board ? (data.factory?.rev ?? "") : ""}` : "";
    });
    createEffect(() => {
        const asked = key();
        if (!asked || ctx.visibility() !== "active") return;
        const board = asked.slice(0, asked.indexOf("\n"));
        let live = true;
        void Promise.resolve()
            .then(() => RpcApi.FactoryExportCommand(TabRpcClient, { board }))
            .then((res) => {
                const gates = res.plan.gates;
                if (live) setPlan({ board, graph: Array.isArray(gates) ? factoryPlanGraph(gates as FactoryPlanGate[]) : DEFAULT_FACTORY_GRAPH });
            })
            .catch(() => {
                if (live) setPlan({ board, graph: DEFAULT_FACTORY_GRAPH });
            });
        onCleanup(() => {
            live = false;
        });
    });
    return createMemo(() => {
        const own = plan();
        return own && own.board === slug() ? own.graph : null;
    });
}

/**
 * The selected board's factory ledger: refetched when the board shown changes, the queue moves, or a
 * factory was just created here; never while dormant (the read is a whole-ledger fetch). A board with
 * no factory record yields no ledger section, and a failed read hides it the same way.
 */
function useFactoryLedger(
    ctx: PaneTabHostContext,
    slug: () => string | null,
    changed: () => number,
    tick: () => number,
    setLedger: (ledger: FactoryLedgerData | null) => void
): void {
    let shownBoard: string | null = null;
    createEffect(() => {
        const board = slug();
        changed();
        tick();
        // A board switch drops the previous board's ledger at once: its Undo buttons would send the
        // old board's change ids against the board now shown.
        if (board !== shownBoard) {
            shownBoard = board;
            setLedger(null);
        }
        if (!board) return;
        if (ctx.visibility() !== "active") return;
        let live = true;
        void Promise.resolve()
            .then(() => RpcApi.FactoryLedgerCommand(TabRpcClient, { board }))
            .then((res) => {
                if (live && res.board.slug === board) setLedger(res);
            })
            .catch(() => {
                if (live) setLedger(null);
            });
        onCleanup(() => {
            live = false;
        });
    });
}

/** A factory retired elsewhere shows in its own ledger first: read the factories again, so the pane leaves it. */
function useFactoryRetired(factories: Factories, ledger: () => FactoryLedgerData | null): void {
    createEffect(() => {
        const data = ledger();
        if (data && !data.factory && data.board.slug === untrack(factories.slug)) void factories.refresh();
    });
}

/** Follows a one-shot `factory:new` in the pane's meta (the widget bar's "New factory" menu entry): clears it, then opens the picker. */
function useFactoryNewMeta(ctx: PaneTabHostContext, setShowNew: (show: boolean) => void): void {
    createEffect(() => {
        if (ctx.meta()?.["factory:new"]) {
            void ctx.setMeta({ "factory:new": null });
            setShowNew(true);
        }
    });
}

/** Follows a one-shot `factory:setup` in the pane's meta (the palette's "Set up a factory"): clears it, then shows the types. A later board hides that list. */
function useFactorySetupMeta(ctx: PaneTabHostContext, slug: () => string | null, setShowSetup: (show: boolean) => void): void {
    createEffect(() => {
        if (ctx.meta()?.["factory:setup"]) {
            void ctx.setMeta({ "factory:setup": null });
            setShowSetup(true);
        }
    });
    // The first board, filled in when the list arrives, is not a switch. The next one is.
    let board = untrack(slug);
    createEffect(() => {
        const next = slug();
        const prev = board;
        board = next;
        if (prev !== null && next !== prev) setShowSetup(false);
    });
}

/** Read the ledger again when the work queue moves: an agent's change to a factory is written to its board. */
function useFactoryChanges(setChanged: (pick: (n: number) => number) => void): void {
    onMount(() => onCleanup(onMuxEvent(WpsEvent.WorkQueueChanged, () => setChanged((n) => n + 1))));
}

/** Follows `factory:board` in the pane's meta, so a deep link or a reused open of an already-open pane switches its factory. */
function useFactoryBoardMeta(ctx: PaneTabHostContext, factories: Factories, setSelected: (selected: Selection | null) => void): void {
    // Read untracked: the effect follows the meta alone, so the picker's own pick (which lands before the async meta write)
    // cannot bounce the pane back to the previous factory.
    createEffect(() => {
        const board = ctx.meta()?.["factory:board"];
        if (typeof board === "string" && board !== untrack(factories.wanted)) {
            factories.want(board);
            setSelected(null);
        }
    });
}

/** The Drone that automates a stage, where the graph definition names one: open it on its graph (§5 step 3). */
function openDrone(droneId: string): void {
    void openDestination({ view: "drone", place: "graph", values: { drone: droneId } }, { source: { kind: "person", via: "click" } });
}

/** The graph memos the pane renders from: the model, its chain and lone Needs node, and the selected node/gate. */
function useFactorySelection(
    boards: () => KanbanBoardInfo[],
    slug: () => string | null,
    graph: () => KanbanFactoryGraph | null,
    selected: () => Selection | null
) {
    const stages = createMemo(() => stagesOfBoard(infoOf(boards(), slug())));
    const model = createMemo(() => {
        const own = graph();
        return own ? factoryModel(own, stages()) : { nodes: [], gates: [] };
    });
    // The chain carries every node except a lone Needs stage, drawn apart as the overlay it is (§1.1).
    const chain = createMemo(() => model().nodes.filter((n) => !(n.sources.length === 1 && n.sources[0] === "needs")));
    const needsNode = createMemo(() => model().nodes.find((n) => n.sources.length === 1 && n.sources[0] === "needs") ?? null);
    const selectedNode = createMemo<FactoryNode | null>(() => {
        const sel = selected();
        return sel?.kind === "node" ? (model().nodes.find((n) => n.id === sel.id) ?? null) : null;
    });
    const selectedGate = createMemo<FactoryGate | null>(() => {
        const sel = selected();
        return sel?.kind === "gate" ? (model().gates.find((g) => g.id === sel.id) ?? null) : null;
    });
    return { model, chain, needsNode, selectedNode, selectedGate };
}

/** A line the pane says after something happened; `made` names the factory just created, whose board it links. */
interface FactoryNote {
    text: string;
    made?: string;
}

/** That line, dismissible. */
function FactoryCreatedNote(props: { note: FactoryNote | null; boards: KanbanBoardInfo[]; onBoardRefused: (why: string) => void; onDismiss: () => void }) {
    return (
        <Show when={props.note}>
            {(note) => (
                <div class="factory-created-note" role="status">
                    <div class="factory-created-note__body">
                        <p>{note().text}</p>
                        <Show when={infoOf(props.boards, note().made ?? "")}>{(board) => <FactoryBoardLink board={board()} onRefused={props.onBoardRefused} />}</Show>
                    </div>
                    <CloseButton label={t("factory.dismissCreatedNote")} onClick={() => props.onDismiss()} />
                </div>
            )}
        </Show>
    );
}

/** The pane's actions on factories: show a just-created one, switch between them, and undo a ledger change. */
function useFactoryActions(deps: {
    ctx: PaneTabHostContext;
    factories: Factories;
    setSelected: (selected: Selection | null) => void;
    setShowNew: (show: boolean) => void;
    setShowSetup: (show: boolean) => void;
    setCreatedNote: (note: FactoryNote | null) => void;
    setLedger: (ledger: FactoryLedgerData | null) => void;
    setLedgerTick: (pick: (n: number) => number) => void;
}) {
    const [undoError, setUndoError] = createSignal<string | null>(null);

    // A factory just created from the picker: close the picker, switch to its board, and leave its
    // one-line summary where the person can read it before the ledger section below explains more.
    const onFactoryCreated = (boardSlug: string, summary: string) => {
        deps.setShowNew(false);
        deps.setShowSetup(false);
        setUndoError(null);
        deps.setLedger(null);
        deps.setCreatedNote({ text: summary, made: boardSlug });
        deps.setSelected(null);
        deps.factories.made(boardSlug);
        void deps.ctx.setMeta({ "factory:board": boardSlug });
        void deps.factories.refresh();
        deps.setLedgerTick((n) => n + 1);
    };

    /** Switch the factory shown, clearing the selection, the previous one's ledger and notes, and recording the pick in the pane's meta. */
    const switchBoard = (next: string) => {
        deps.factories.want(next);
        deps.setSelected(null);
        deps.setLedger(null);
        setUndoError(null);
        deps.setCreatedNote(null);
        void deps.ctx.setMeta({ "factory:board": next });
    };

    // Undo one ledger change (§3.4): the summary lands in the note line, a refusal (an error string naming why, and any safe
    // part) stays with the ledger. Undoing a creation archives its board, so the factories are read again and the pane shows
    // another one, or the templates.
    const onUndoChange = (changeId: string): Promise<void> => {
        const board = deps.factories.slug();
        if (!board) return Promise.resolve();
        setUndoError(null);
        return Promise.resolve()
            .then(() => RpcApi.FactoryUndoCommand(TabRpcClient, { board, change_set: changeId }))
            .then(async (res) => {
                deps.setCreatedNote({ text: res.summary });
                // An undo may also have renamed or regrouped stages, which the factory list carries.
                await deps.factories.refresh();
                if (!res.archived) deps.setLedgerTick((n) => n + 1);
                // The ids of the factory that is gone mean nothing on the one now shown.
                else if (deps.factories.slug() !== board) deps.setSelected(null);
            })
            .catch((err: unknown) => setUndoError(err instanceof Error ? err.message : String(err)))
            .then(() => undefined);
    };

    return { onFactoryCreated, onUndoChange, undoError, switchBoard };
}

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const saved = ctx.meta()?.["factory:board"];
    const factories = useFactories(typeof saved === "string" ? saved : null, () => ctx.visibility() === "active");
    const boards = () => factories.list() ?? [];
    const slug = factories.slug;
    // No factory to show: the pane says what one is and offers the templates, and nothing else.
    const none = () => factories.list() !== null && slug() === null;
    const [selected, setSelected] = createSignal<Selection | null>(null);
    const [zoomLevel, setZoomLevel] = createSignal(1);
    const [narrow, setNarrow] = createSignal(false);
    const [changed, setChanged] = createSignal(0);
    const [showNew, setShowNew] = createSignal(false);
    const [showSetup, setShowSetup] = createSignal(false);
    const [ledger, setLedger] = createSignal<FactoryLedgerData | null>(null);
    const [ledgerTick, setLedgerTick] = createSignal(0);
    const [createdNote, setCreatedNote] = createSignal<FactoryNote | null>(null);
    const say = (text: string) => void setCreatedNote({ text });
    // A board that would not open is gone or archived: say so, and read the factories again so the pane leaves it.
    const boardRefused = (why: string) => {
        say(why);
        void factories.refresh();
    };
    const [containerEl, setContainerEl] = createSignal<HTMLDivElement>();

    useFactoryChanges(setChanged);
    useFactoryNarrow(containerEl, setNarrow);
    useFactoryLedger(ctx, slug, changed, ledgerTick, setLedger);
    useFactoryRetired(factories, ledger);

    useFactoryBoardMeta(ctx, factories, setSelected);
    useFactoryNewMeta(ctx, setShowNew);
    useFactorySetupMeta(ctx, slug, setShowSetup);
    const run = useFactoryRun(() => ledger()?.factory?.template, slug);

    const graph = useFactoryPlanGraph(ctx, slug, ledger);
    const { model, chain, needsNode, selectedNode, selectedGate } = useFactorySelection(boards, slug, graph, selected);
    const { onFactoryCreated, onUndoChange, undoError, switchBoard } = useFactoryActions({
        ctx,
        factories,
        setSelected,
        setShowNew,
        setShowSetup,
        setCreatedNote,
        setLedger,
        setLedgerTick,
    });

    const component = () => (
        <div
            class="factory"
            classList={{ "factory--narrow": narrow(), "factory--empty": none() }}
            style={{ zoom: paneZoom(ctx.blockId, ctx.meta()) }}
            ref={(el) => setContainerEl(el)}
        >
            <Show when={slug()}>
                <FactoryToolbar
                    boards={boards()}
                    slug={slug()}
                    narrow={narrow()}
                    zoom={zoomLevel()}
                    onBoard={switchBoard}
                    onZoom={setZoomLevel}
                    onNewFactory={() => setShowNew(true)}
                    onRun={run.onRun()}
                    onBoardRefused={boardRefused}
                />
            </Show>
            <FactoryRunSlot run={run} slug={slug()} boards={boards()} onSent={say} />
            <Show when={showNew()}>
                <FactoryNewPanel onCreated={onFactoryCreated} onClose={() => setShowNew(false)} />
            </Show>
            <FactoryOfferReach ledger={ledger()} creating={showNew()} forced={showSetup() || none()} onMade={onFactoryCreated} />
            <FactoryCreatedNote note={createdNote()} boards={boards()} onBoardRefused={boardRefused} onDismiss={() => setCreatedNote(null)} />
            <Show when={slug()}>
                <div class="factory-main">
                    <FactoryGraph
                        chain={chain()}
                        gates={model().gates}
                        needs={needsNode()}
                        narrow={narrow()}
                        zoom={zoomLevel()}
                        blockId={ctx.blockId}
                        selected={selected()}
                        onPickNode={(id) => setSelected({ kind: "node", id })}
                        onPickGate={(id) => setSelected({ kind: "gate", id })}
                    />
                    <Show when={selected()}>
                        <FactoryDetail node={selectedNode()} gate={selectedGate()} onOpenDrone={openDrone} />
                    </Show>
                    <FactoryLedgerList data={ledger()} onUndo={onUndoChange} undoError={undoError()} />
                </div>
            </Show>
        </div>
    );

    return { component };
}
