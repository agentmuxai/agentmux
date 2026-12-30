// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §4): one factory's flow as a chart, its stages with
// the checkpoints between them, and a detail panel for the selected checkpoint. It shows factories only (factory-list.ts) and
// no Kanban tasks; it links to the factory's board (factory-board-link.tsx). A factory
// can be made here from a template and run, and its change history shows beside the graph
// (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.2, §3.4).

import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, untrack, type Accessor, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button, CloseButton, Select, TabbedPane } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import english from "@/app/i18n/locales/en.json";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { sectionKeyOf, sectionOf } from "@/app/store/pane-sections";
import { createBlockSplitHorizontally } from "@/app/store/block-layout-actions";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { openDestination } from "@/app/deeplinks/open";
import { getLayoutModelForStaticTab } from "@/layout/index";
import { infoOf } from "../kanban/kanban-boards";
import { stagesOfBoard } from "../kanban/kanban-stages";
import type { KanbanBoardInfo, KanbanFactoryGraph } from "../kanban/kanban-types";

import {
    DEFAULT_FACTORY_GRAPH,
    factoryModel,
    factoryPlanGraph,
    type FactoryGate,
    type FactoryNode,
    type FactoryPlanGate,
} from "./factory-graph";
import { FactoryBoardLink } from "./factory-board-link";
import { FactoryFlowLine, factoryGateName, factoryStepWords, factorySteps, type FactoryFlowStep } from "./factory-flow";
import { clearOfRule } from "./factory-rule-clear";
import { FactoryLedgerList, FactoryNewPanel, type FactoryLedgerData } from "./factory-templates";
import { useFactories, type Factories } from "./factory-list";
import { FactoryRunSlot, useFactoryRun } from "./factory-run";
import { FactoryHome } from "./factory-home";
import { FactoryPage } from "./factory-page";
import { FactoryOfferReach } from "./factory-offer";
import { FactoryWork } from "./factory-work";
import { FACTORY_SECTIONS, type FactorySection } from "./factory-sections";
import { markFactoryUsed } from "./factory-used";

import "../drone/drone-view.scss";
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
        return { label: factoryGateName(gate), rule: t(`factory.gate.${gate.id}.rule`) };
    }
    if (!gate.who && !gate.needs) return { label: gate.label || gate.id, rule: "" };
    const needs = gate.needs === "computed" ? t("factory.gateNeeds.computed") : t("factory.gateNeeds.marks");
    const resets = gate.resetsOn === "new_head" ? ` · ${t("factory.gateResets.newHead")}` : "";
    return { label: gate.label || gate.id, rule: `${gateWhoWords(gate.who)} · ${needs}${resets}` };
}

/** One stage of the chart: its name. Only a stage that a Drone automates opens anything, so only that one is a button. */
function FactoryNodeButton(props: { node: FactoryNode; selected: boolean; onPick: (id: string) => void }) {
    return (
        <Show when={props.node.drone} fallback={<span data-factory-node={props.node.id}>{props.node.stage.name}</span>}>
            <Button density="compact" tone="quiet" pressed={props.selected} data-factory-node={props.node.id} onClick={() => props.onPick(props.node.id)}>
                {props.node.stage.name}
            </Button>
        </Show>
    );
}

/** One gate of the chart, in the template view's words ("Stops for you", "Check"); pressing it shows its rule. */
function FactoryGateButton(props: { gate: FactoryGate; words: string; selected: boolean; onPick: (id: string) => void }) {
    const rule = gateWords(props.gate).rule;
    return (
        <Button density="compact" tone="quiet" pressed={props.selected} data-factory-gate={props.gate.id} {...tip(rule)} onClick={() => props.onPick(props.gate.id)}>
            {props.words}
        </Button>
    );
}

/** The factory picker, the "New factory" entry, Run and the shown factory's board (§4.4). */
function FactoryToolbar(props: {
    boards: KanbanBoardInfo[];
    slug: string | null;
    onBoard: (slug: string) => void;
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
        </div>
    );
}

/**
 * The factory's flow (§4.2): the chart the template view showed, its gates and any Drone stage as buttons. A lone Needs
 * stage is said below the line, as there (§1.1).
 */
export function FactoryGraph(props: {
    chain: FactoryNode[];
    gates: FactoryGate[];
    needs: FactoryNode | null;
    selected: Selection | null;
    onPickNode: (id: string) => void;
    onPickGate: (id: string) => void;
}) {
    const steps = createMemo(() => factorySteps(props.chain, props.gates));
    const nodeById = createMemo(() => new Map(props.chain.map((n) => [n.id, n] as const)));
    const gateById = createMemo(() => new Map(props.gates.map((g) => [g.id, g] as const)));
    const picked = (kind: Selection["kind"], id: string) => props.selected?.kind === kind && props.selected.id === id;
    const draw = (step: FactoryFlowStep) =>
        step.kind === "stage" ? (
            <FactoryNodeButton node={nodeById().get(step.id)!} selected={picked("node", step.id)} onPick={props.onPickNode} />
        ) : (
            <FactoryGateButton gate={gateById().get(step.id)!} words={factoryStepWords(step)} selected={picked("gate", step.id)} onPick={props.onPickGate} />
        );
    // Not on a mouse press's focus: a step that moved between press and release would lose the click.
    const onFocusIn = (e: FocusEvent) => {
        const at = e.target as HTMLElement;
        if (at.matches(":focus-visible")) clearOfRule(at);
    };
    return (
        <div class="factory-graph factory-flow" onClick={(e) => clearOfRule((e.target as HTMLElement).closest("button"))} onFocusIn={onFocusIn}>
            <FactoryFlowLine steps={steps()} draw={draw} />
            <Show when={props.needs}>
                {(node) => (
                    <p class="factory-flow__aside">
                        {t("factory.flow.aside", { stage: node().stage.name })}
                        <Show when={node().drone}>
                            {" "}
                            <FactoryNodeButton node={node()} selected={picked("node", node().id)} onPick={props.onPickNode} />
                        </Show>
                    </p>
                )}
            </Show>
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

/** A new agent pane beside this one, on its picker. An enlarged pane is put back first, or it would cover the new one. */
async function openAgentBeside(blockId: string): Promise<void> {
    await createBlockSplitHorizontally({ meta: { view: "agent" } }, blockId, "after");
    const layout = getLayoutModelForStaticTab();
    if (layout.magnifiedNodeId) await layout.magnifyNodeToggle(layout.magnifiedNodeId);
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

/** How long the cards wait after the work queue moves before they read the factories again: it moves often. */
export const CARDS_REREAD_MS = 5_000;

/** On the cards, a factory an agent has just made (a new board) turns up: at most one read per wait. An open factory is left
 *  alone, so its page is not drawn again under the person. */
function useCardsReread(changed: () => number, onCards: () => boolean, refresh: () => Promise<void>): void {
    let waiting: ReturnType<typeof setTimeout> | undefined;
    createEffect(
        on(
            changed,
            () => {
                if (!untrack(onCards) || waiting !== undefined) return;
                waiting = setTimeout(() => {
                    waiting = undefined;
                    void refresh();
                }, CARDS_REREAD_MS);
            },
            { defer: true }
        )
    );
    onCleanup(() => clearTimeout(waiting));
}

/** The pane's section, kept in its meta as the Drone keeps its own, and left for Factories when a factory is opened. */
function useFactorySection(ctx: PaneTabHostContext) {
    const section = () => sectionOf(FACTORY_SECTIONS, "factory", ctx.meta());
    const select = (next: FactorySection) => void ctx.setMeta({ [sectionKeyOf("factory")]: next });
    // A memo, so only a change of factory counts, not any other change of the meta.
    const board = createMemo(() => ctx.meta()?.["factory:board"]);
    createEffect(
        on(
            board,
            (next) => {
                if (typeof next === "string" && untrack(section) !== "factories") select("factories");
            },
            { defer: true }
        )
    );
    return { section, select };
}

/** The Factories and Work tabs along the top, as the Drone pane has its Drones and Runs. */
function FactorySections(props: { section: FactorySection; onSelect: (next: FactorySection) => void; factories: JSX.Element; work: JSX.Element }) {
    return (
        <div class="drone-pane">
            <TabbedPane
                class="drone-tabs"
                items={FACTORY_SECTIONS.items.map((s) => ({ id: s.id as FactorySection, label: s.label, icon: s.icon }))}
                value={props.section}
                onChange={props.onSelect}
                ariaLabel={t("factory.page.sections")}
                panelClass="drone-tab-panel"
            >
                <div class="drone-section-pane" classList={{ "is-hidden": props.section !== "work" }}>
                    <Show when={props.section === "work"}>{props.work}</Show>
                </div>
                <div class="drone-section-pane" classList={{ "is-hidden": props.section !== "factories" }}>
                    {props.factories}
                </div>
            </TabbedPane>
        </div>
    );
}

/** Whether the pane shows the cards or one factory, and the moves between them. */
function useFactoryCards(deps: {
    ctx: PaneTabHostContext;
    saved: unknown;
    factories: Factories;
    boards: () => Parameters<typeof infoOf>[0];
    changed: () => number;
    switchBoard: (next: string) => void;
    onFactoryCreated: (boardSlug: string, summary: string) => void;
    say: (text: string) => void;
}) {
    const { ctx, saved, factories, boards, changed, switchBoard, onFactoryCreated, say } = deps;
    const slug = factories.slug;
    // The pane opens on the cards, and on one factory when it was opened for it.
    const [home, setHome] = createSignal(typeof saved !== "string");
    createEffect(() => {
        if (typeof ctx.meta()?.["factory:board"] === "string") setHome(false);
    });
    const open = (next: string) => {
        markFactoryUsed(next);
        // Switching to the board already shown would drop its ledger with nothing to read it again.
        if (next !== slug()) switchBoard(next);
        else void ctx.setMeta({ "factory:board": next });
        setHome(false);
    };
    const back = () => {
        setHome(true);
        void ctx.setMeta({ "factory:board": null });
    };
    const made = (next: string, summary: string) => {
        markFactoryUsed(next);
        onFactoryCreated(next, summary);
        say(t("factory.page.created"));
        setHome(false);
    };
    // Only the factory asked for is shown: one that is gone leaves the cards, not some other factory.
    const shownBoard = () => (factories.wanted() === slug() ? infoOf(boards(), slug()) : null);
    useCardsReread(changed, () => home() || !shownBoard(), factories.refresh);
    return { home, shownBoard, open, back, made };
}

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const saved = ctx.meta()?.["factory:board"];
    const factories = useFactories(typeof saved === "string" ? saved : null, () => ctx.visibility() === "active");
    const boards = () => factories.list() ?? [];
    const slug = factories.slug;
    // No factory to show: the pane says what one is and offers the templates, and nothing else.
    const none = () => factories.list() !== null && slug() === null;
    const [selected, setSelected] = createSignal<Selection | null>(null);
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

    const { home, shownBoard, open, back, made } = useFactoryCards({ ctx, saved, factories, boards, changed, switchBoard, onFactoryCreated, say });
    const { section, select } = useFactorySection(ctx);
    const openFromWork = (next: string) => {
        select("factories");
        open(next);
    };

    const page = () => (
        <div
            class="factory"
            classList={{ "factory--narrow": narrow() }}
            style={{ zoom: paneZoom(ctx.blockId, ctx.meta()) }}
            ref={(el) => setContainerEl(el)}
        >
            <FactoryCreatedNote note={createdNote()} boards={boards()} onBoardRefused={boardRefused} onDismiss={() => setCreatedNote(null)} />
            {/* Keyed by the factory, not by its board record: a re-read of the factories keeps the page and its tab. */}
            <Show when={!home() && shownBoard()?.slug} keyed fallback={<FactoryHome factories={boards()} onOpen={open} onMade={made} />}>
                {(_slug) => (
                    <FactoryPage
                        board={shownBoard()!}
                        chain={chain()}
                        gates={model().gates}
                        ledger={ledger()}
                        undoError={undoError()}
                        onUndo={onUndoChange}
                        onRun={run.onRun()}
                        onBack={back}
                        onBoardRefused={boardRefused}
                        runSlot={<FactoryRunSlot run={run} slug={slug()} boards={boards()} onSent={say} onCreateAgent={() => openAgentBeside(ctx.blockId)} />}
                    />
                )}
            </Show>
        </div>
    );

    const component = () => (
        <FactorySections
            section={section()}
            onSelect={select}
            factories={page()}
            work={<FactoryWork boards={boards()} zoom={paneZoom(ctx.blockId, ctx.meta())} onOpen={openFromWork} />}
        />
    );

    return { component };
}
