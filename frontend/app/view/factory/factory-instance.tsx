// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §4): the whole factory as
// one read-only graph — the counted stage strip as its header, the stage graph with gates drawn as
// gates, and a detail panel for the selected stage or gate. Counts come from `kanban.stage-counts`;
// clicking a stage opens the Kanban on that board showing only it.

import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show, untrack } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button, IconButton, Select } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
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

import { DEFAULT_FACTORY_GRAPH, factoryModel, type FactoryGate, type FactoryNode } from "./factory-graph";

import "./factory.scss";

/** The width at or under which the graph reflows to a vertical pipeline (§4.4). */
const FACTORY_NARROW_PX = 720;

type Selection = { kind: "node"; id: string } | { kind: "gate"; id: string };

/** The gates the app has words for (`factory.gate.<id>.*`). */
const BUILT_IN_GATES: ReadonlySet<string> = new Set(["spec-approval", "checks", "review", "merge-queue", "look-check", "operator-word"]);

/** A gate's words, from its i18n keys. A gate the app has no words for (one a template names) uses the graph's label and no rule. */
function gateWords(id: string, graphLabel: string | null = null): { label: string; who: string; rule: string } {
    if (!BUILT_IN_GATES.has(id)) return { label: graphLabel ?? id, who: "", rule: "" };
    return {
        label: t(`factory.gate.${id}.label`),
        who: t(`factory.gate.${id}.who`),
        rule: t(`factory.gate.${id}.rule`),
    };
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
    const words = gateWords(props.gate.id, props.gate.label);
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

/** The board picker and the graph zoom controls (hidden in a narrow pane, where the graph reflows instead) (§4.4). */
function FactoryToolbar(props: {
    boards: KanbanBoardInfo[];
    slug: string | null;
    narrow: boolean;
    zoom: number;
    onBoard: (slug: string) => void;
    onZoom: (zoom: number) => void;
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

/** The graph itself: the main chain in graph order, gates after their node, a lone Needs stage drawn apart (§4.2). */
function FactoryGraph(props: {
    chain: FactoryNode[];
    gates: FactoryGate[];
    needs: FactoryNode | null;
    narrow: boolean;
    zoom: number;
    now: number;
    selected: Selection | null;
    onPickNode: (id: string) => void;
    onPickGate: (id: string) => void;
}) {
    const gateAfter = (nodeId: string) => props.gates.filter((g) => g.afterNodeId === nodeId);
    return (
        <div class="factory-graph" classList={{ "factory-graph--narrow": props.narrow }} aria-label={t("factory.graphLabel")}>
            <div class="factory-graph__canvas" style={props.narrow ? undefined : { zoom: props.zoom }}>
                <For each={props.chain}>
                    {(node) => (
                        <>
                            <FactoryNodeButton node={node} now={props.now} selected={props.selected?.kind === "node" && props.selected.id === node.id} onPick={props.onPickNode} />
                            <For each={gateAfter(node.id)}>{(gate) => <FactoryGateButton gate={gate} selected={props.selected?.kind === "gate" && props.selected.id === gate.id} onPick={props.onPickGate} />}</For>
                        </>
                    )}
                </For>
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
                    const words = createMemo(() => gateWords(gate().id, gate().label));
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

/** The board list and its default, fetched once on mount. */
function useFactoryBoards(
    setBoards: (boards: KanbanBoardInfo[]) => void,
    setSlug: (pick: (current: string | null) => string | null) => void
): void {
    onMount(() => {
        void Promise.resolve()
            .then(() => RpcApi.KanbanListCommand(TabRpcClient, {}))
            .then((board) => {
                setBoards(board.boards ?? []);
                setSlug((s) => s ?? board.default_board ?? board.boards?.find((b) => b.default)?.slug ?? null);
            })
            .catch(() => undefined);
    });
}

/** Whether the pane is at or under the narrow width, followed as it resizes. */
function useFactoryNarrow(container: () => HTMLDivElement | undefined, setNarrow: (narrow: boolean) => void): void {
    onMount(() => {
        const el = container();
        if (!el) return;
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
    let container: HTMLDivElement | undefined;

    useFactoryRecount(setChanged);
    useFactoryBoards(setBoards, setSlug);
    useFactoryNarrow(() => container, setNarrow);
    useFactoryCounts(ctx, slug, changed, setCounts);

    useFactoryBoardMeta(ctx, slug, setSlug, setSelected);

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

    const openStageInKanban = (source: string) => {
        const board = slug();
        if (!board) return;
        void openDestination(
            { view: "kanban", place: "stage", values: { board, stage: source } },
            { source: { kind: "person", via: "click" } }
        );
    };

    const component = () => (
        <div
            class="factory"
            classList={{ "factory--narrow": narrow() }}
            style={{ zoom: paneZoom(ctx.blockId, ctx.meta()) }}
            ref={(el) => {
                container = el;
            }}
        >
            <FactoryToolbar
                boards={boards()}
                slug={slug()}
                narrow={narrow()}
                zoom={zoomLevel()}
                onBoard={(next) => {
                    setSlug(next);
                    setSelected(null);
                    void ctx.setMeta({ "factory:board": next });
                }}
                onZoom={setZoomLevel}
            />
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
                    now={now()}
                    selected={selected()}
                    onPickNode={(id) => setSelected({ kind: "node", id })}
                    onPickGate={(id) => setSelected({ kind: "gate", id })}
                />
                <Show when={selected()}>
                    <FactoryDetail node={selectedNode()} gate={selectedGate()} afterNode={gateAfterNode()} now={now()} onOpenStage={openStageInKanban} onOpenDrone={openDrone} />
                </Show>
            </div>
        </div>
    );

    return { component };
}
