// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §4): the whole factory as
// one graph — the counted stage strip as its header, the stage graph with gates drawn as gates, and
// a detail panel for the selected stage or gate. Counts come from `kanban.stage-counts`; clicking a
// stage opens the Kanban on that board showing only it. A board can also be set up as a factory here
// ("New factory", factory-templates.tsx) and a factory board's change ledger shows beside the graph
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
import { formatAge } from "@/app/view/warden-shared/warden-shared";

import { openDestination } from "@/app/deeplinks/open";
import { infoOf } from "../kanban/kanban-boards";
import { KanbanStageStrip } from "../kanban/kanban-stage-strip";
import { stagesOfBoard } from "../kanban/kanban-stages";
import type { KanbanBoardInfo, KanbanGateMark, KanbanGateMarkEffect, KanbanStageCounts } from "../kanban/kanban-types";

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
    factoryWrapWidth,
    type FactoryFlowItem,
    type FactoryGate,
    type FactoryNode,
} from "./factory-graph";
import { FactoryLedgerList, FactoryNewPanel, type FactoryLedgerData } from "./factory-templates";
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
 * A gate's words. The built-in software gates keep their translations; a gate from a stored
 * factory's graph (another template's gates have no `factory.gate.<id>.*` keys) speaks in its
 * own label and who/needs/resets_on instead of showing raw keys. A gate with neither words nor
 * who/needs of its own uses the graph's label and no rule.
 */
function gateWords(gate: FactoryGate): { label: string; who: string; rule: string } {
    if (`factory.gate.${gate.id}.label` in english) {
        return {
            label: t(`factory.gate.${gate.id}.label`),
            who: t(`factory.gate.${gate.id}.who`),
            rule: t(`factory.gate.${gate.id}.rule`),
        };
    }
    if (!gate.who && !gate.needs) return { label: gate.label || gate.id, who: "", rule: "" };
    const who = gateWhoWords(gate.who);
    const needs = gate.needs === "computed" ? t("factory.gateNeeds.computed") : t("factory.gateNeeds.marks");
    const resets = gate.resetsOn === "new_head" ? ` · ${t("factory.gateResets.newHead")}` : "";
    return { label: gate.label || gate.id, who, rule: `${who} · ${needs}${resets}` };
}

/** What a mark is worth now, in words. */
function markEffectWords(effect: KanbanGateMarkEffect): string {
    switch (effect) {
        case "passed":
            return t("factory.mark.passed");
        case "passed_unattested":
            return t("factory.mark.passedUnattested");
        case "passed_stale":
            return t("factory.mark.passedStale");
        case "reset":
            return t("factory.mark.reset");
        case "failed":
            return t("factory.mark.failed");
    }
}

/** A node's words: its stage name, how many tasks wait in it, and how long the oldest has waited. */
function nodeWords(node: FactoryNode, now: number): string {
    const tasks = t(node.count === 1 ? "kanbanBoard.collapsed.tasks.one" : "kanbanBoard.collapsed.tasks.other", { count: node.count });
    const oldest = node.oldestUpdatedAt === null ? "" : `, ${t("kanbanBoard.collapsed.oldest", { age: formatAge(Math.max(0, now - node.oldestUpdatedAt)) })}`;
    return `${node.stage.name}: ${tasks}${oldest}`;
}

/** One stage of the graph, as a pressed-when-selected button (§1.1). */
function FactoryNodeButton(props: { node: FactoryNode; now: number; selected: boolean; onPick: (id: string) => void }) {
    return (
        <Button
            density="compact"
            tone="quiet"
            pressed={props.selected}
            class="factory-node"
            data-factory-node={props.node.id}
            aria-label={nodeWords(props.node, props.now)}
            onClick={() => props.onPick(props.node.id)}
        >
            <span class="factory-node__name">{props.node.stage.name}</span>
            <span class="factory-node__count">{props.node.count}</span>
            <Show when={props.node.oldestUpdatedAt !== null}>
                <span class="factory-node__oldest">{t("kanbanBoard.collapsed.oldest", { age: formatAge(Math.max(0, props.now - (props.node.oldestUpdatedAt as number))) })}</span>
            </Show>
        </Button>
    );
}

/** One gate of the graph, drawn as a gate button with its waiting count or its rule-only label (§1.3). */
function FactoryGateButton(props: { gate: FactoryGate; selected: boolean; onPick: (id: string) => void }) {
    const words = gateWords(props.gate);
    const waiting = props.gate.count === null ? t("factory.ruleOnly") : t(props.gate.count === 1 ? "factory.gate.waiting.one" : "factory.gate.waiting.other", { count: props.gate.count });
    const failing = props.gate.failing > 0 ? `, ${t("factory.gate.failing", { count: props.gate.failing })}` : "";
    return (
        <Button
            density="compact"
            tone="quiet"
            pressed={props.selected}
            class={`factory-gate${props.gate.tracked ? "" : " factory-gate--rule-only"}${props.gate.failing > 0 ? " factory-gate--failing" : ""}`}
            data-factory-gate={props.gate.id}
            aria-label={`${words.label}: ${waiting}${failing}`}
            {...tip([words.rule, words.who && `(${words.who})`].filter(Boolean).join(" "))}
            onClick={() => props.onPick(props.gate.id)}
        >
            <span class="factory-gate__diamond" aria-hidden="true">
                ◆
            </span>
            <span class="factory-gate__label">{words.label}</span>
            <span class="factory-gate__count">{props.gate.count ?? "—"}</span>
        </Button>
    );
}

/** The board picker, the "New factory" entry, and the graph zoom controls (hidden in a narrow pane, where the graph reflows instead) (§4.4). */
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
}) {
    return (
        <div class="factory-toolbar">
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
    now: number;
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
                                        now={props.now}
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
                            <FactoryNodeButton node={node()} now={props.now} selected={props.selected?.kind === "node" && props.selected.id === node().id} onPick={props.onPickNode} />
                        </span>
                    )}
                </Show>
            </div>
        </div>
    );
}

/** A marked gate's recent marks: who marked what, how long ago, and what it is worth now. A mark that does not count is drawn
 *  outlined and says why; a person's words appear only as the quote this machine heard (the Factory MuxAPI spec 2.3). */
function FactoryMarks(props: { marks: KanbanGateMark[]; now: number }) {
    return (
        <section class="factory-marks" aria-label={t("factory.gate.recentMarks")}>
            <h4>{t("factory.gate.recentMarks")}</h4>
            <ul>
                <For each={props.marks}>
                    {(m) => (
                        <li class={`factory-mark factory-mark--${m.effect}`} data-factory-mark={m.task}>
                            <span>
                                {t("factory.mark.line", { task: m.task, effect: markEffectWords(m.effect), by: m.by, age: formatAge(Math.max(0, props.now - m.at)) })}
                            </span>
                            <Show when={m.quote}>{(q) => <q class="factory-mark__quote">{t("factory.mark.quote", { text: q().text, person: q().person })}</q>}</Show>
                            <Show when={m.note}>
                                <span class="factory-mark__note">{m.note}</span>
                            </Show>
                        </li>
                    )}
                </For>
            </ul>
        </section>
    );
}

/** The detail panel for the selected stage or gate, with its way into the Kanban (§4.2). Exported for its render test. */
export function FactoryDetail(props: {
    node: FactoryNode | null;
    gate: FactoryGate | null;
    afterNode: FactoryNode | undefined;
    now: number;
    onOpenStage: (source: string) => void;
    onOpenDrone: (droneId: string) => void;
}) {
    return (
        <aside class="factory-detail" aria-label={t("factory.detailLabel")}>
            <Show when={props.node}>
                {(node) => (
                    <>
                        <h3>{node().stage.name}</h3>
                        <p>{nodeWords(node(), props.now)}</p>
                        <Show when={node().held > 0}>
                            <p>{t("kanbanBoard.collapsed.onHold", { n: node().held })}</p>
                        </Show>
                        <Show when={node().medianTokens !== null}>
                            {/* A stage grouping several sources shows a count-weighted median of the per-source medians, which is approximate. */}
                            <p>{t(node().sources.length > 1 ? "factory.medianTokensApprox" : "factory.medianTokens", { n: node().medianTokens as number })}</p>
                        </Show>
                        <Button density="compact" tone="quiet" onClick={() => props.onOpenStage(node().sources[0])}>
                            {t("factory.openInKanban")}
                        </Button>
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
                            <p>
                                {words().who ? `${words().who} · ` : ""}
                                {gate().count === null
                                    ? t("factory.ruleOnly")
                                    : t(gate().count === 1 ? "factory.gate.waiting.one" : "factory.gate.waiting.other", { count: gate().count as number })}
                            </p>
                            <Show when={gate().failing > 0}>
                                <p class="factory-gate__failing">{t("factory.gate.failing", { count: gate().failing })}</p>
                            </Show>
                            <Show when={gate().recent.length > 0}>
                                <FactoryMarks marks={gate().recent} now={props.now} />
                            </Show>
                            <Show when={props.afterNode?.sources[0]}>
                                {(source) => (
                                    <Button density="compact" tone="quiet" onClick={() => props.onOpenStage(source())}>
                                        {t("factory.openFollowingStage", { stage: props.afterNode?.stage.name ?? "" })}
                                    </Button>
                                )}
                            </Show>
                        </>
                    );
                }}
            </Show>
        </aside>
    );
}

/** The boards the pane offers: archived ones (a factory creation undone archives its board) are left out. */
function liveBoards(boards: KanbanBoardInfo[] | undefined): KanbanBoardInfo[] {
    return (boards ?? []).filter((b) => !b.archived);
}

/** The board list and its default, fetched once on mount. */
function useFactoryBoards(
    setBoards: (boards: KanbanBoardInfo[]) => void,
    setSlug: (pick: (current: string | null) => string | null) => void
): void {
    onMount(() => {
        void Promise.resolve()
            .then(() => RpcApi.KanbanListCommand(TabRpcClient, {}))
            .then((board) => {
                const live = liveBoards(board.boards);
                setBoards(live);
                setSlug((s) => s ?? board.default_board ?? live.find((b) => b.default)?.slug ?? live[0]?.slug ?? null);
            })
            .catch(() => undefined);
    });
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
 * The live counts for the selected board: refetched when the board shown changes, the queue moves, or
 * the pane becomes active; never while dormant (the server read is a whole-board aggregation).
 */
function useFactoryCounts(
    ctx: PaneTabHostContext,
    slug: () => string | null,
    changed: () => number,
    setCounts: (counts: KanbanStageCounts) => void
): void {
    createEffect(() => {
        const board = slug();
        changed();
        if (!board || ctx.visibility() !== "active") return;
        let live = true;
        void Promise.resolve()
            .then(() => RpcApi.KanbanStageCountsCommand(TabRpcClient, { board }))
            .then((res) => {
                if (live && res.board === board) setCounts(res);
            })
            .catch(() => undefined);
        onCleanup(() => {
            live = false;
        });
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

/** Recount when the queue moves, or when an agent marks a gate (so the gate's count and its recent marks move). */
function useFactoryRecount(setChanged: (pick: (n: number) => number) => void): void {
    onMount(() => onCleanup(onMuxEvent(WpsEvent.WorkQueueChanged, () => setChanged((n) => n + 1))));
    onMount(() => onCleanup(onMuxEvent(WpsEvent.FactoryGate, () => setChanged((n) => n + 1))));
}

/** Follows `factory:board` in the pane's meta, so a deep link or a reused open of an already-open pane switches its board. */
function useFactoryBoardMeta(
    ctx: PaneTabHostContext,
    slug: () => string | null,
    setSlug: (slug: string) => void,
    setSelected: (selected: Selection | null) => void
): void {
    // The slug is read untracked: the effect follows the meta alone, so the picker's own setSlug
    // (which lands before the async meta write) cannot bounce the pane back to the previous board.
    createEffect(() => {
        const board = ctx.meta()?.["factory:board"];
        if (typeof board === "string" && board !== untrack(slug)) {
            setSlug(board);
            setSelected(null);
        }
    });
}

/** The Drone that automates a stage, where the graph definition names one: open it on its graph (§5 step 3). */
function openDrone(droneId: string): void {
    void openDestination({ view: "drone", place: "graph", values: { drone: droneId } }, { source: { kind: "person", via: "click" } });
}

/** The graph memos the pane renders from: stages, model and its clock, the chain and lone Needs node, and the selected node/gate. */
function useFactorySelection(
    boards: () => KanbanBoardInfo[],
    slug: () => string | null,
    counts: () => KanbanStageCounts | null,
    selected: () => Selection | null
) {
    const stages = createMemo(() => stagesOfBoard(infoOf(boards(), slug())));
    const model = createMemo(() => factoryModel(counts()?.graph ?? DEFAULT_FACTORY_GRAPH, counts(), stages()));
    const now = () => counts()?.now ?? Date.now();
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
    const gateAfterNode = createMemo(() => {
        const gate = selectedGate();
        return gate ? model().nodes.find((n) => n.id === gate.afterNodeId) : undefined;
    });
    return { stages, model, now, chain, needsNode, selectedNode, selectedGate, gateAfterNode };
}

/** The one-line note a creation or an undo leaves behind, dismissible. */
function FactoryCreatedNote(props: { note: string | null; onDismiss: () => void }) {
    return (
        <Show when={props.note}>
            {(note) => (
                <div class="factory-created-note" role="status">
                    <p>{note()}</p>
                    <CloseButton label={t("factory.dismissCreatedNote")} onClick={() => props.onDismiss()} />
                </div>
            )}
        </Show>
    );
}

/** The pane's actions on boards and factories: open a stage in the Kanban, adopt a just-created factory's board, and undo a ledger change. */
function useFactoryActions(deps: {
    ctx: PaneTabHostContext;
    slug: () => string | null;
    setSlug: (slug: string | null) => void;
    setBoards: (boards: KanbanBoardInfo[]) => void;
    setSelected: (selected: Selection | null) => void;
    setShowNew: (show: boolean) => void;
    setShowSetup: (show: boolean) => void;
    setCreatedNote: (note: string | null) => void;
    setLedger: (ledger: FactoryLedgerData | null) => void;
    setLedgerTick: (pick: (n: number) => number) => void;
}) {
    const [undoError, setUndoError] = createSignal<string | null>(null);

    const refreshBoards = () =>
        Promise.resolve()
            .then(() => RpcApi.KanbanListCommand(TabRpcClient, {}))
            .then((board) => {
                deps.setBoards(liveBoards(board.boards));
                return board;
            })
            .catch(() => null);

    const openStageInKanban = (source: string) => {
        const board = deps.slug();
        if (!board) return;
        void openDestination(
            { view: "kanban", place: "stage", values: { board, stage: source } },
            { source: { kind: "person", via: "click" } }
        );
    };

    // A factory just created from the picker: close the picker, switch to its board, and leave its
    // one-line summary where the person can read it before the ledger section below explains more.
    const onFactoryCreated = (boardSlug: string, summary: string) => {
        deps.setShowNew(false);
        deps.setShowSetup(false);
        setUndoError(null);
        deps.setLedger(null);
        deps.setCreatedNote(summary);
        deps.setSelected(null);
        deps.setSlug(boardSlug);
        void deps.ctx.setMeta({ "factory:board": boardSlug });
        void refreshBoards();
        deps.setLedgerTick((n) => n + 1);
    };

    /** Switch the board shown, clearing the selection, the previous board's ledger and notes, and recording the pick in the pane's meta. */
    const switchBoard = (next: string) => {
        deps.setSlug(next);
        deps.setSelected(null);
        deps.setLedger(null);
        setUndoError(null);
        deps.setCreatedNote(null);
        void deps.ctx.setMeta({ "factory:board": next });
    };

    // Undo one ledger change (§3.4): the summary lands in the note line, a refusal (an error string
    // naming why, and any safe part) stays with the ledger. Undoing a creation archives its board, so
    // the pane then falls back to the default board.
    const onUndoChange = (changeId: string): Promise<void> => {
        const board = deps.slug();
        if (!board) return Promise.resolve();
        setUndoError(null);
        return Promise.resolve()
            .then(() => RpcApi.FactoryUndoCommand(TabRpcClient, { board, change_set: changeId }))
            .then((res) => {
                deps.setCreatedNote(res.summary);
                if (!res.archived) {
                    // The undo may have reverted stage names or grouping: refetch the board list the
                    // graph derives its stages from, not only the ledger.
                    void refreshBoards();
                    deps.setLedgerTick((n) => n + 1);
                    return undefined;
                }
                return refreshBoards().then((list) => {
                    // The person may have switched boards while the undo was in flight; their choice
                    // stands, and only the pane still showing the undone board falls back.
                    if (deps.slug() !== board) return;
                    const live = liveBoards(list?.boards);
                    const next =
                        (list?.default_board && live.some((b) => b.slug === list.default_board) ? list.default_board : undefined) ??
                        live.find((b) => b.default)?.slug ??
                        live[0]?.slug ??
                        null;
                    deps.setLedger(null);
                    deps.setSlug(next);
                    if (next) void deps.ctx.setMeta({ "factory:board": next });
                    deps.setSelected(null);
                });
            })
            .catch((err: unknown) => setUndoError(err instanceof Error ? err.message : String(err)))
            .then(() => undefined);
    };

    return { openStageInKanban, onFactoryCreated, onUndoChange, undoError, switchBoard };
}

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const [boards, setBoards] = createSignal<KanbanBoardInfo[]>([]);
    const [slug, setSlug] = createSignal<string | null>(
        typeof ctx.meta()?.["factory:board"] === "string" ? (ctx.meta()?.["factory:board"] as string) : null
    );
    const [counts, setCounts] = createSignal<KanbanStageCounts | null>(null);
    const [selected, setSelected] = createSignal<Selection | null>(null);
    const [zoomLevel, setZoomLevel] = createSignal(1);
    const [narrow, setNarrow] = createSignal(false);
    const [changed, setChanged] = createSignal(0);
    const [showNew, setShowNew] = createSignal(false);
    const [showSetup, setShowSetup] = createSignal(false);
    const [ledger, setLedger] = createSignal<FactoryLedgerData | null>(null);
    const [ledgerTick, setLedgerTick] = createSignal(0);
    const [createdNote, setCreatedNote] = createSignal<string | null>(null);
    const [containerEl, setContainerEl] = createSignal<HTMLDivElement>();

    useFactoryRecount(setChanged);
    useFactoryBoards(setBoards, setSlug);
    useFactoryNarrow(containerEl, setNarrow);
    useFactoryCounts(ctx, slug, changed, setCounts);
    useFactoryLedger(ctx, slug, changed, ledgerTick, setLedger);

    useFactoryBoardMeta(ctx, slug, setSlug, setSelected);
    useFactoryNewMeta(ctx, setShowNew);
    useFactorySetupMeta(ctx, slug, setShowSetup);
    const run = useFactoryRun(() => ledger()?.factory?.template, slug);

    const { stages, model, now, chain, needsNode, selectedNode, selectedGate, gateAfterNode } = useFactorySelection(boards, slug, counts, selected);
    const { openStageInKanban, onFactoryCreated, onUndoChange, undoError, switchBoard } = useFactoryActions({
        ctx,
        slug,
        setSlug,
        setBoards,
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
            classList={{ "factory--narrow": narrow() }}
            style={{ zoom: paneZoom(ctx.blockId, ctx.meta()) }}
            ref={(el) => setContainerEl(el)}
        >
            <FactoryToolbar
                boards={boards()}
                slug={slug()}
                narrow={narrow()}
                zoom={zoomLevel()}
                onBoard={switchBoard}
                onZoom={setZoomLevel}
                onNewFactory={() => setShowNew(true)}
                onRun={run.onRun()}
            />
            <FactoryRunSlot run={run} slug={slug()} boards={boards()} onSent={setCreatedNote} />
            <Show when={showNew()}>
                <FactoryNewPanel onCreated={onFactoryCreated} onClose={() => setShowNew(false)} />
            </Show>
            <FactoryOfferReach ledger={ledger()} creating={showNew()} forced={showSetup()} onMade={onFactoryCreated} />
            <FactoryCreatedNote note={createdNote()} onDismiss={() => setCreatedNote(null)} />
            <KanbanStageStrip
                stages={stages()}
                counts={counts()}
                now={now()}
                onPick={(stageId) => {
                    const node = model().nodes.find((n) => n.stage.id === stageId);
                    if (node) setSelected({ kind: "node", id: node.id });
                }}
            />
            <div class="factory-main">
                <FactoryGraph
                    chain={chain()}
                    gates={model().gates}
                    needs={needsNode()}
                    narrow={narrow()}
                    zoom={zoomLevel()}
                    blockId={ctx.blockId}
                    now={now()}
                    selected={selected()}
                    onPickNode={(id) => setSelected({ kind: "node", id })}
                    onPickGate={(id) => setSelected({ kind: "gate", id })}
                />
                <Show when={selected()}>
                    <FactoryDetail node={selectedNode()} gate={selectedGate()} afterNode={gateAfterNode()} now={now()} onOpenStage={openStageInKanban} onOpenDrone={openDrone} />
                </Show>
                <FactoryLedgerList data={ledger()} onUndo={onUndoChange} undoError={undoError()} />
            </div>
        </div>
    );

    return { component };
}
