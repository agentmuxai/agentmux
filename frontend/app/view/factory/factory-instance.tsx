// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane (docs/specs/SPEC_FACTORY_FROM_EXISTING_PARTS_2026_12_23.md): the factories and the templates as cards,
// one factory's page (factory-page.tsx), and the Work of them all (factory-work.tsx). A factory is made here from a
// template and run, and its change history shows on its page
// (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.2, §3.4).

import { createEffect, createMemo, createSignal, on, onCleanup, onMount, Show, untrack, type Accessor, type JSX } from "solid-js";

import { CloseButton, TabbedPane } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { sectionKeyOf, sectionOf } from "@/app/store/pane-sections";
import { createBlockSplitHorizontally } from "@/app/store/block-layout-actions";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { getLayoutModelForStaticTab } from "@/layout/index";
import { infoOf } from "../kanban/kanban-boards";
import { stagesOfBoard } from "../kanban/kanban-stages";
import type { KanbanBoardInfo, KanbanFactoryGraph } from "../kanban/kanban-types";

import {
    DEFAULT_FACTORY_GRAPH,
    factoryModel,
    factoryPlanGraph,
    type FactoryPlanGate,
} from "./factory-graph";
import { FactoryBoardLink } from "./factory-board-link";
import type { FactoryLedgerData } from "./factory-templates";
import { useFactories, type Factories } from "./factory-list";
import { FactoryRunSlot, useFactoryRun } from "./factory-run";
import { FactoryHome } from "./factory-home";
import { FactoryPage } from "./factory-page";
import { FactoryWork } from "./factory-work";
import { FACTORY_SECTIONS, type FactorySection } from "./factory-sections";
import { markFactoryUsed } from "./factory-used";

import "../drone/drone-view.scss";
import "./factory.scss";

/** The width at or under which the pane counts as narrow (`factory--narrow` on its root). */
const FACTORY_NARROW_PX = 720;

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

/** Follows the one-shot `factory:new` (the widget menu's "New factory") and `factory:setup` (the palette's "Set up a
 *  factory") in the pane's meta: the cards come up at their templates. One write, so no half of it brings the page back. */
function useTemplatesAsked(ctx: PaneTabHostContext, show: () => void): void {
    createEffect(() => {
        const meta = ctx.meta();
        if (!meta?.["factory:new"] && !meta?.["factory:setup"]) return;
        void ctx.setMeta({ "factory:new": null, "factory:setup": null, "factory:board": null, [sectionKeyOf("factory")]: "factories" });
        untrack(show);
    });
}

/** Read the ledger again when the work queue moves: an agent's change to a factory is written to its board. */
function useFactoryChanges(setChanged: (pick: (n: number) => number) => void): void {
    onMount(() => onCleanup(onMuxEvent(WpsEvent.WorkQueueChanged, () => setChanged((n) => n + 1))));
}

/** Follows `factory:board` in the pane's meta, so a deep link or a reused open of an already-open pane switches its factory. */
function useFactoryBoardMeta(ctx: PaneTabHostContext, factories: Factories): void {
    // Read untracked: the effect follows the meta alone, so the picker's own pick (which lands before the async meta write)
    // cannot bounce the pane back to the previous factory.
    createEffect(() => {
        const board = ctx.meta()?.["factory:board"];
        if (typeof board === "string" && board !== untrack(factories.wanted)) {
            factories.want(board);
        }
    });
}

/** A new agent pane beside this one, on its picker. An enlarged pane is put back first, or it would cover the new one. */
async function openAgentBeside(blockId: string): Promise<void> {
    await createBlockSplitHorizontally({ meta: { view: "agent" } }, blockId, "after");
    const layout = getLayoutModelForStaticTab();
    if (layout.magnifiedNodeId) await layout.magnifyNodeToggle(layout.magnifiedNodeId);
}

/** The graph's stages and checkpoints, as the factory page draws them. */
function useFactoryChain(boards: () => KanbanBoardInfo[], slug: () => string | null, graph: () => KanbanFactoryGraph | null) {
    const stages = createMemo(() => stagesOfBoard(infoOf(boards(), slug())));
    const model = createMemo(() => {
        const own = graph();
        return own ? factoryModel(own, stages()) : { nodes: [], gates: [] };
    });
    // A lone Needs stage is not a step of the line.
    const chain = createMemo(() => model().nodes.filter((n) => !(n.sources.length === 1 && n.sources[0] === "needs")));
    return { model, chain };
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
    setCreatedNote: (note: FactoryNote | null) => void;
    setLedger: (ledger: FactoryLedgerData | null) => void;
    setLedgerTick: (pick: (n: number) => number) => void;
}) {
    const [undoError, setUndoError] = createSignal<string | null>(null);

    // A factory just created from a template: switch to its board, and leave its one-line summary where the person can
    // read it before the ledger explains more.
    const onFactoryCreated = (boardSlug: string, summary: string) => {
        setUndoError(null);
        deps.setLedger(null);
        deps.setCreatedNote({ text: summary, made: boardSlug });
        deps.factories.made(boardSlug);
        void deps.ctx.setMeta({ "factory:board": boardSlug });
        void deps.factories.refresh();
        deps.setLedgerTick((n) => n + 1);
    };

    /** Switch the factory shown, clearing the previous one's ledger and notes, and recording the pick in the pane's meta. */
    const switchBoard = (next: string) => {
        deps.factories.want(next);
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

/** A factory the pane was asked to show on its Work tab, until the tab has shown it (`used`): the tab is made again each
 *  time it is opened, and must not be sent back to that factory. */
function useWorkAsked(ctx: PaneTabHostContext) {
    const [asked, setAsked] = createSignal<{ slug: string } | null>(null);
    createEffect(() => {
        const slug = ctx.meta()?.["factory:workOf"];
        if (typeof slug !== "string") return;
        setAsked({ slug });
        void ctx.setMeta({ "factory:workOf": null });
    });
    return { asked, used: () => void setAsked(null) };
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
    dismissNote: () => void;
}) {
    const { ctx, saved, factories, boards, changed, switchBoard, onFactoryCreated } = deps;
    const slug = factories.slug;
    // The pane opens on the cards, and on one factory when it was opened for it.
    const [home, setHome] = createSignal(typeof saved !== "string");
    const [atTemplates, setAtTemplates] = createSignal(false);
    useTemplatesAsked(ctx, () => {
        setHome(true);
        setAtTemplates(true);
    });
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
        deps.dismissNote();
        setHome(true);
        void ctx.setMeta({ "factory:board": null });
    };
    const made = (next: string, summary: string) => {
        markFactoryUsed(next);
        onFactoryCreated(next, summary);
        setHome(false);
    };
    // Only the factory asked for is shown: one that is gone leaves the cards, not some other factory.
    const shownBoard = () => (factories.wanted() === slug() ? infoOf(boards(), slug()) : null);
    // The Work tab lists every factory, so it needs one made elsewhere as much as the cards do.
    const listsAll = () => home() || !shownBoard() || sectionOf(FACTORY_SECTIONS, "factory", ctx.meta()) === "work";
    useCardsReread(changed, listsAll, factories.refresh);
    return { home, shownBoard, open, back, made, atTemplates, reachedTemplates: () => void setAtTemplates(false) };
}

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const saved = ctx.meta()?.["factory:board"];
    const factories = useFactories(typeof saved === "string" ? saved : null, () => ctx.visibility() === "active");
    const boards = () => factories.list() ?? [];
    const slug = factories.slug;
    const [narrow, setNarrow] = createSignal(false);
    const [changed, setChanged] = createSignal(0);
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

    useFactoryBoardMeta(ctx, factories);
    const run = useFactoryRun(() => ledger()?.factory?.template, slug);

    const graph = useFactoryPlanGraph(ctx, slug, ledger);
    const { model, chain } = useFactoryChain(boards, slug, graph);
    const { onFactoryCreated, onUndoChange, undoError, switchBoard } = useFactoryActions({
        ctx,
        factories,
        setCreatedNote,
        setLedger,
        setLedgerTick,
    });

    const { home, shownBoard, open, back, made, atTemplates, reachedTemplates } = useFactoryCards({ ctx, saved, factories, boards, changed, switchBoard, onFactoryCreated, dismissNote: () => void setCreatedNote(null) });
    const { section, select } = useFactorySection(ctx);
    const workAsked = useWorkAsked(ctx);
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
            <Show when={!home() && shownBoard()?.slug} keyed fallback={<FactoryHome factories={boards()} onOpen={open} onMade={made} atTemplates={atTemplates()} onAtTemplates={reachedTemplates} />}>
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
            work={
                <FactoryWork boards={boards()} active={ctx.visibility() === "active"} zoom={paneZoom(ctx.blockId, ctx.meta())} onOpen={openFromWork} asked={workAsked.asked()} onAsked={workAsked.used} />
            }
        />
    );

    return { component };
}
