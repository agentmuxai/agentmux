// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban's stages over a set of tasks (SPEC_WARDEN_KANBAN_2026_10_20.md §6.3;
// SPEC_KANBAN_STAGES_COLOURS_AND_NARROW_VIEW_2026_10_23.md §4; SPEC_KANBAN_CUSTOM_STAGES_2026_11_16.md §8.3): the
// whole board, or one repository's lane of it (§6.11). A stage shows some of the eight sources the board
// computes (Backlog … Released); the default board has one stage per source. A stage of waiting sources
// groups its cards by the agent each task waits for, each group a drop target; untracked work sits in the
// stage that shows In progress; Review's load in the stage that shows Review; cancelled tasks folded under
// the stage that shows Merged.

import { dropTargetForElements } from "@atlaskit/pragmatic-drag-and-drop/element/adapter";
import { createMemo, createSignal, For, onCleanup, onMount, Show, type JSX, type Setter } from "solid-js";

import { kanbanCardItemType } from "@/app/drag/drag-types";
import { Button, IconButton, MenuTrigger, type MenuEntry } from "@/app/element/ui";
import { t as tr } from "@/app/i18n/i18n";
import { settingsAtom } from "@/app/store/global";
import { formatAge } from "@/app/view/warden-shared/warden-shared";

import { tip } from "@/app/element/tip";
import { AgentChip, agentStateWords, KanbanCard, UntrackedCard } from "./kanban-card";
import { backlogGroups, backlogOrder, columnOf, columnStats, headingSizeOf, rankBetween, rankOf, reviewLoad, type BacklogGroup, type ColumnStats } from "./kanban-columns";
import type { KanbanModel } from "./kanban-model";
import { KanbanSectionBar, sectionOrder, useSectionBar, type SectionBarEntry } from "./kanban-section-bar";
import { DEFAULT_SORT_DIR, flipSortDir, SORT_KEYS, sortKeyLabel, sortTip, type SortChoice } from "./kanban-sort";
import { stageNameBreaks } from "./kanban-stage-name";
import {
    defaultStages,
    isFinishedStage,
    isWaitingStage,
    parseCollapsedStages,
    stageTasks,
    type KanbanStage,
} from "./kanban-stages";
import { KanbanStageStrip } from "./kanban-stage-strip";
import type { KanbanAgent, KanbanStageCounts, KanbanTask } from "./kanban-types";
import { useKeptTopCard } from "./kanban-top-card";
import { LARGE_BOARD, LARGE_BOARD_WINDOW_MIN, WindowedList } from "./kanban-window";

import "./kanban-stage-colours.scss";

/** A reorder writes this list's id only when the card has none and the list has one. Every other reorder
 *  changes rank only. A card from another list is given this list's id, or its slug when it has none. */
function moveOnto(group: BacklogGroup, id: string): { action: "move"; id: string; rank: number; agent?: string } {
    const last = [...group.tasks].sort(backlogOrder).pop();
    const rank = rankBetween(last ? rankOf(last) : undefined, undefined);
    const card = group.tasks.find((t) => t.id === id);
    if (card) {
        if (!card.target_agent_uid && group.uid) return { action: "move", id, agent: group.uid, rank };
        return { action: "move", id, rank };
    }
    return { action: "move", id, agent: group.uid || group.key, rank };
}

/** The words srv uses when the id names an agent this computer no longer has. */
const AGENT_GONE = "that agent is no longer on this computer";

/** Drop `id` on `group`. A reorder whose list id is gone is refused whole, so the rank is sent on its own. */
async function placeDropped(model: KanbanModel, group: BacklogGroup, id: string): Promise<void> {
    const move = moveOnto(group, id);
    const res = await model.act(move);
    if (res !== null || !move.agent) return;
    if (!group.tasks.some((t) => t.id === id)) return;
    if (model.error() !== AGENT_GONE) return;
    await model.act({ action: "move", id, rank: move.rank });
}

/** A drop target for Kanban cards; `hover` shows it will take the card. */
export function useCardDrop(
    el: () => HTMLElement | undefined,
    onDrop: (id: string) => void,
    enabled: () => boolean = () => true
): () => boolean {
    const [hover, setHover] = createSignal(false);
    onMount(() => {
        const element = el();
        if (!element) return;
        onCleanup(
            dropTargetForElements({
                element,
                canDrop: ({ source }) => source.data.type === kanbanCardItemType && enabled(),
                onDragEnter: () => setHover(true),
                onDragLeave: () => setHover(false),
                onDrop: ({ source }) => {
                    setHover(false);
                    const id = source.data.id;
                    // After pragmatic-dnd finishes dispatching: the move re-renders the dragged card.
                    if (typeof id === "string") setTimeout(() => onDrop(id), 0);
                },
            })
        );
    });
    return hover;
}

function BacklogGroupView(props: {
    group: BacklogGroup;
    model: KanbanModel;
    now: number;
    agents: KanbanAgent[];
    colors?: Record<string, string>;
    holding: (agent: string) => KanbanTask | undefined;
    onOpen: (t: KanbanTask) => void;
    /** Longest list drawn whole (kanban-window.tsx). */
    windowMin?: number;
    /** The task whose drawer is open: its card is drawn wherever it is. */
    openId?: string | null;
    oneRepository?: boolean;
}): JSX.Element {
    let el: HTMLDivElement | undefined;
    // Dropped here: at the end of this list's manual order, whatever sort the section shows (D10).
    const hover = useCardDrop(
        () => el,
        (id) => {
            void placeDropped(props.model, props.group, id);
        }
    );
    // The list's id wins. A slug counts only for a holder that recorded no id, so two
    // known ids that share a slug stay two holders.
    const busyOn = () => {
        const uid = props.group.uid;
        const slug = props.group.key;
        if (uid) {
            const byUid = props.holding(uid);
            if (byUid?.claimed_by_uid === uid) return byUid;
        }
        if (!slug) return undefined;
        const bySlug = props.holding(slug);
        if (bySlug && !bySlug.claimed_by_uid && bySlug.claimed_by === slug) return bySlug;
        return undefined;
    };
    return (
        <div ref={el} class="kanban-group" classList={{ "kanban-drop--hover": hover() }}>
            <div class="kanban-group__head">
                <Show when={props.group.key} fallback={<span class="kanban-group__anyone">{tr("kanban.drawer.anyone")}</span>}>
                    <AgentChip
                        name={props.group.label}
                        agent={props.group.agent}
                        uid={props.group.uid || undefined}
                        colors={props.colors}
                    />
                </Show>
                <span class="warden-manager-dim">
                    <Show
                        when={busyOn()}
                        fallback={
                            <Show when={props.group.agent} fallback={tr("kanbanBoard.group.waiting", { n: props.group.tasks.length })}>
                                {(a) =>
                                    tr("kanbanBoard.group.waitingState", {
                                        n: props.group.tasks.length,
                                        state: agentStateWords(a().state),
                                    })
                                }
                            </Show>
                        }
                    >
                        {(b) =>
                            tr("kanbanBoard.group.waitingBusy", { n: props.group.tasks.length, num: String(b().card.num) })
                        }
                    </Show>
                </span>
            </div>
            <WindowedList
                items={props.group.tasks}
                min={props.windowMin}
                keep={props.openId}
                keyOf={(t) => t.id}
                each={(t) => (
                    <KanbanCard
                        task={t()}
                        now={props.now}
                        agents={props.agents}
                        colors={props.colors}
                        onOpen={props.onOpen}
                        oneRepository={props.oneRepository}
                    />
                )}
            />
        </div>
    );
}

/** A collapsed column: a thin strip with the column's name written down it and its stats, one button
 *  that opens the column again. A waiting column's strip still takes a dropped card. */
function CollapsedColumn(props: {
    label: string;
    /** Whether the strip takes a dropped card (a stage of waiting sources). */
    drops: boolean;
    stats: ColumnStats;
    onExpand: () => void;
    onDrop: (id: string) => void;
}): JSX.Element {
    let el: HTMLButtonElement | undefined;
    const hover = useCardDrop(
        () => el,
        props.onDrop,
        () => props.drops
    );
    const words = () => {
        const s = props.stats;
        const parts = [tr("kanbanBoard.collapsed.tasks", { count: s.count })];
        if (s.held > 0) parts.push(tr("kanbanBoard.collapsed.onHold", { n: s.held }));
        if (s.oldestMs > 0) parts.push(tr("kanbanBoard.collapsed.oldest", { age: formatAge(s.oldestMs) }));
        return parts.join(", ");
    };
    return (
        <Button
            ref={el}
            density="compact"
            tone="quiet"
            class={hover() ? "kanban-collapsed kanban-drop--hover" : "kanban-collapsed"}
            aria-label={tr("kanbanBoard.collapsed.expand", { label: props.label, words: words() })}
            aria-expanded={false}
            title={tr("kanbanBoard.collapsed.clickToExpand", { label: props.label, words: words() })}
            onClick={props.onExpand}
        >
            <i class="fa-solid fa-chevron-right kanban-collapsed__chevron" aria-hidden="true" />
            <span class="kanban-collapsed__count">{props.stats.count}</span>
            <span class="kanban-collapsed__name">{props.label}</span>
            <Show when={props.stats.held > 0}>
                <span class="kanban-collapsed__stat">{tr("kanbanBoard.collapsed.held", { n: props.stats.held })}</span>
            </Show>
            <Show when={props.stats.oldestMs > 0}>
                <span class="kanban-collapsed__stat">{tr("kanbanBoard.collapsed.oldest", { age: formatAge(props.stats.oldestMs) })}</span>
            </Show>
        </Button>
    );
}

interface BoardProps {
    tasks: KanbanTask[];
    untracked: KanbanAgent[];
    agents: KanbanAgent[];
    model: KanbanModel;
    now: number;
    holding: (agent: string) => KanbanTask | undefined;
    onOpen: (t: KanbanTask) => void;
    onOpenAgent: (blockId: string) => void;
    /** The task whose drawer is open: its card is drawn wherever it is in its list. */
    openId?: string | null;
    /** The board's stages, in the order they are drawn (the person's own); the default eight when absent. */
    stages?: readonly KanbanStage[];
    /** Review's soft limit (`kanban:reviewlimit`): past it the header says so. 0: none. */
    reviewLimit: number;
    /** How many tasks the whole board has in Review, which the limit is about (a lane holds some). */
    reviewTotal: number;
    /** The colours of agents not running here, by uid (`agent_colors`). */
    colors?: Record<string, string>;
    /** The narrow layout (§8): one list, every section foldable, the finished ones folded until opened. */
    narrow?: boolean;
    /** The narrow list's bar of links to its sections and Collapse all, at the head of the list (not in a lane). */
    sectionBar?: boolean;
    /** The board's tasks, filtered or not, are of one repository: its name tells nothing. */
    oneRepository?: boolean;
    /** The stages collapsed to a strip, by id (wide layout only; the narrow list folds its own). */
    collapsed?: readonly string[];
    /** Collapse or expand a stage; without it the board has no collapse control. */
    onToggleCollapsed?: (id: string) => void;
    /** Per-stage sort choices for the board shown (kanban-sort.ts); absent: Manual order everywhere. */
    sorts?: Readonly<Record<string, SortChoice>>;
    /** Set or clear (Manual) one stage's sort. */
    onSort?: (stageId: string, choice: SortChoice | null) => void;
    /** Per-stage counts (`kanban.stage-counts`) for the counted strip above the board; absent: no strip. */
    stageCounts?: KanbanStageCounts | null;
}

/** What the board's stages share: the props, which stages are folded or collapsed, Review's load, and
 *  whether the cancelled tasks under Merged are shown. */
interface BoardState {
    props: BoardProps;
    groups: (stage: KanbanStage) => BacklogGroup[];
    /** One stage's sort, or null for Manual order. */
    sort: (stageId: string) => SortChoice | null;
    foldable: (stage: KanbanStage) => boolean;
    folded: (stage: KanbanStage) => boolean;
    toggle: (id: string) => void;
    /** Fold every section, or open every one (the bar's Collapse all and Expand all). */
    setAllFolded: (fold: boolean) => void;
    /** Open a section if it is folded (a link of the bar goes to it). */
    open: (id: string) => void;
    allFolded: () => boolean;
    stripped: (id: string) => boolean;
    gridColumns: () => string | undefined;
    review: () => ReturnType<typeof reviewLoad>;
    /** Longest list drawn whole: shorter on a large board. */
    windowMin: () => number | undefined;
    over: () => boolean;
    showCancelled: () => boolean;
    setShowCancelled: Setter<boolean>;
}

const DEFAULT_STAGES = defaultStages();

/** The stages a board draws. */
const stagesOf = (props: BoardProps): readonly KanbanStage[] => props.stages ?? DEFAULT_STAGES;

function createBoardState(props: BoardProps): BoardState {
    const sort = (stageId: string) => props.sorts?.[stageId] ?? null;
    const groups = (stage: KanbanStage) => backlogGroups(props.tasks, props.agents, stage.takes, sort(stage.id));
    // In the narrow list every section can fold, and the finished stages (Merged and Released by default) start
    // folded: one header line each. What the person set is kept by stage; a stage with no entry has its default.
    const [folds, setFolds] = createSignal<ReadonlyMap<string, boolean>>(new Map());
    const foldable = (_stage: KanbanStage) => !!props.narrow;
    const folded = (stage: KanbanStage) => !!props.narrow && (folds().get(stage.id) ?? isFinishedStage(stage));
    const setFold = (map: ReadonlyMap<string, boolean>, id: string, fold: boolean) => new Map(map).set(id, fold);
    const toggle = (id: string) => {
        const stage = stagesOf(props).find((s) => s.id === id);
        if (stage) setFolds((m) => setFold(m, id, !folded(stage)));
    };
    const open = (id: string) => setFolds((m) => setFold(m, id, false));
    const setAllFolded = (fold: boolean) => setFolds(new Map(stagesOf(props).map((s) => [s.id, fold] as const)));
    const allFolded = () => stagesOf(props).length > 0 && stagesOf(props).every((s) => folded(s));
    const collapsedSet = createMemo(
        () => new Set(props.narrow || !props.onToggleCollapsed ? [] : parseCollapsedStages(props.collapsed, stagesOf(props)))
    );
    const stripped = (id: string) => collapsedSet().has(id);
    // Collapsed stages take a strip's width; the rest share what is left, as they did.
    const gridColumns = () =>
        collapsedSet().size === 0
            ? undefined
            : stagesOf(props).map((s) => (stripped(s.id) ? "var(--kanban-strip-width)" : "minmax(160px, 1fr)")).join(" ");
    // The tasks in Review are sorted out when the board changes; a tick only ages them.
    const inReview = createMemo(() => props.tasks.filter((t) => columnOf(t) === "review"));
    const review = createMemo(() => reviewLoad(inReview(), props.now));
    // Once large, the board stays drawn as large: a task or a filter taking it back under the line would swap every
    // middling list between drawn whole and drawn in part, and build all its cards again.
    const large = createMemo<boolean>((was) => was || props.tasks.length > LARGE_BOARD, false);
    const windowMin = () => (large() ? LARGE_BOARD_WINDOW_MIN : undefined);
    const over = () => props.reviewLimit > 0 && props.reviewTotal > props.reviewLimit;
    const [showCancelled, setShowCancelled] = createSignal(false);
    return {
        props,
        groups,
        sort,
        foldable,
        folded,
        toggle,
        setAllFolded,
        open,
        allFolded,
        stripped,
        gridColumns,
        review,
        windowMin,
        over,
        showCancelled,
        setShowCancelled,
    };
}

/** The number a stage's header shows: its tasks (cancelled ones sit under Merged, folded), and the untracked agents in the stage that shows In progress. */
function stageCount(props: BoardProps, stage: KanbanStage): number {
    const tasks = stageTasks(props.tasks, stage);
    const finished = stage.takes.includes("merged") ? tasks.filter((t) => t.state !== "cancelled") : tasks;
    return finished.length + (stage.takes.includes("progress") ? props.untracked.length : 0);
}

type Keep = () => string | null | undefined;

export function KanbanBoard(props: BoardProps): JSX.Element {
    const s = createBoardState(props);
    let board: HTMLDivElement | undefined;
    const keptCard = useKeptTopCard(() => board, () => !!props.narrow);
    const sections = () => sectionOrder(stagesOf(props));
    const entries = (): SectionBarEntry[] =>
        sections().map((stage) => ({ id: stage.id, name: stage.name, colour: stage.colour, count: stageCount(props, stage) }));
    const sectionEl = (id: string) => board?.querySelector<HTMLElement>(`section[data-stage-id="${id}"]`) ?? null;
    const bar = useSectionBar(() => board, () => sections().map((st) => st.id), sectionEl, () => !!props.narrow && !!props.sectionBar);
    // A link opens its section if it is folded and brings its header to the top, under the bar (the sections keep a
    // scroll margin for it). After the open has drawn, so the section has its height.
    const go = (id: string) => {
        s.open(id);
        queueMicrotask(() => {
            sectionEl(id)?.scrollIntoView({ block: "start" });
            bar.pin(id);
        });
    };
    // The stage the counted strip shows alone: every other stage collapsed to its strip.
    const focusedStage = createMemo(() => {
        const stages = stagesOf(props);
        if (props.narrow || stages.length < 2) return null;
        const open = stages.filter((st) => !s.stripped(st.id));
        return open.length === 1 && stages.every((st) => st.id === open[0].id || s.stripped(st.id)) ? open[0].id : null;
    });
    /** A click on the counted strip: go to the stage (narrow), show only it (wide), or undo that. */
    const pickStage = (id: string) => {
        if (props.narrow) {
            go(id);
            return;
        }
        if (!props.onToggleCollapsed) return;
        if (focusedStage() === id) {
            for (const st of stagesOf(props)) {
                if (s.stripped(st.id)) props.onToggleCollapsed(st.id);
            }
            return;
        }
        for (const st of stagesOf(props)) {
            if ((st.id !== id) !== s.stripped(st.id)) props.onToggleCollapsed(st.id);
        }
    };
    return (
        <div ref={board} class="kanban-board" style={{
                "grid-template-columns": s.gridColumns(),
                "--kanban-heading-size": `${headingSizeOf((settingsAtom() ?? {}) as Record<string, unknown>)}px`,
            }}
        >
            <Show when={props.stageCounts}>
                <KanbanStageStrip stages={stagesOf(props)} counts={props.stageCounts ?? null} now={props.now} focusedId={focusedStage()} onPick={pickStage} />
            </Show>
            <Show when={props.narrow && props.sectionBar}>
                <KanbanSectionBar
                    entries={entries()}
                    allFolded={s.allFolded()}
                    current={bar.current()}
                    onGo={go}
                    onToggleAll={() => s.setAllFolded(!s.allFolded())}
                    bindBar={bar.bindBar}
                />
            </Show>
            <For each={stagesOf(props)}>{(stage) => <ColumnSection s={s} stage={stage} keep={() => keptCard(stage.id) ?? props.openId} />}</For>
        </div>
    );
}

/** `keep`: the card this stage's lists draw wherever the view is. */
function ColumnSection({ s, stage, keep }: { s: BoardState; stage: KanbanStage; keep: Keep }) {
    const { props, folded, stripped } = s;
    // Filtered and sorted once for each new set of tasks, not once for each reader (nor on each tick).
    const tasks = createMemo(() => stageTasks(props.tasks, stage, s.sort(stage.id)));
    const holdsMerged = stage.takes.includes("merged");
    const holdsProgress = stage.takes.includes("progress");
    const finished = () => (holdsMerged ? tasks().filter((t) => t.state !== "cancelled") : tasks());
    const cancelled = () => (holdsMerged ? tasks().filter((t) => t.state === "cancelled") : []);
    // A stage that takes backlog stays open when empty, so a card can be dropped on it.
    const takesBacklogDrops = isWaitingStage(stage) && stage.takes.includes("backlog");
    return (
        <section
            class="kanban-column"
            data-stage-colour={stage.colour}
            classList={{
                [`kanban-column--${stage.id}`]: true,
                "kanban-column--has-needs": stage.takes.includes("needs"),
                "kanban-column--empty":
                    finished().length + cancelled().length === 0 &&
                    !(holdsProgress && props.untracked.length > 0) &&
                    !takesBacklogDrops,
                "kanban-column--folded": folded(stage),
                "kanban-column--collapsed": stripped(stage.id),
            }}
            data-stage-id={stage.id}
            aria-label={stage.name}
        >
            <Show when={!stripped(stage.id)} fallback={<ColumnStrip s={s} stage={stage} tasks={tasks} />}>
                <ColumnHead s={s} stage={stage} count={stageCount(props, stage)} />
                {/* A folded section is its head alone: no cards are drawn for a list nobody can see. */}
                <Show when={!folded(stage)}>
                    <Show when={!isWaitingStage(stage)} fallback={<WaitingList s={s} stage={stage} keep={keep} />}>
                        <ColumnList s={s} stage={stage} keep={keep} finished={finished} cancelled={cancelled} />
                    </Show>
                </Show>
            </Show>
        </section>
    );
}

function ColumnStrip({ s, stage, tasks }: { s: BoardState; stage: KanbanStage; tasks: () => KanbanTask[] }) {
    const { props } = s;
    // Read in several places on the strip: worked out once a change.
    const stats = createMemo(() => columnStats(tasks(), props.now, stage.takes.includes("progress") ? props.untracked.length : 0));
    return (
        <CollapsedColumn
            label={stage.name}
            drops={isWaitingStage(stage)}
            stats={stats()}
            onExpand={() => props.onToggleCollapsed?.(stage.id)}
            onDrop={(id) => {
                // Dropped on a waiting stage's strip: the task waits for anyone, at
                // the end of the column's manual order (D10).
                const last = [...tasks()].sort(backlogOrder).pop();
                void props.model.act({
                    action: "move",
                    id,
                    agent: "",
                    rank: rankBetween(last ? rankOf(last) : undefined, undefined),
                });
            }}
        />
    );
}

/** A stage's head. A component, so a refresh writes the new count into the head that is there; called as a function
 *  inside the section's markup it was built again each time the tasks array changed, which is every refresh. */
function ColumnHead(head: { s: BoardState; stage: KanbanStage; count: number }) {
    // `count` is read where it is shown, never taken out of `head` here: it is what changes.
    const { s, stage } = head;
    const { props, foldable, folded, toggle } = s;
    return (
        <div
            class="kanban-column__head"
            classList={{ "kanban-column__head--foldable": foldable(stage) }}
            role={foldable(stage) ? "button" : undefined}
            tabindex={foldable(stage) ? 0 : undefined}
            aria-expanded={foldable(stage) ? !folded(stage) : undefined}
            onClick={() => foldable(stage) && toggle(stage.id)}
            onKeyDown={(e) => {
                if (foldable(stage) && (e.key === "Enter" || e.key === " ")) {
                    e.preventDefault();
                    toggle(stage.id);
                }
            }}
        >
            <span class="kanban-column__label" classList={{ "kanban-column__label--break": stageNameBreaks(stage.name) }}>
                <Show when={foldable(stage)}>
                    <i class={`fa-solid fa-chevron-${folded(stage) ? "right" : "down"}`} aria-hidden="true" />
                </Show>
                {stage.name}
            </span>
            <ColumnCount s={s} stage={stage} count={head.count} />
            <ColumnSortButton
                stageId={stage.id}
                stageName={stage.name}
                sort={s.sort(stage.id)}
                onSort={(choice) => props.onSort?.(stage.id, choice)}
            />
            <Show when={!props.narrow && props.onToggleCollapsed}>
                {(toggleCollapsed) => (
                    <IconButton
                        icon="chevron-left"
                        label={tr("kanbanBoard.column.collapse", { name: stage.name })}
                        class="kanban-column__collapse"
                        aria-expanded={true}
                        onClick={(e) => {
                            e.stopPropagation();
                            toggleCollapsed()(stage.id);
                        }}
                    />
                )}
            </Show>
        </div>
    );
}

/** The sort menu's rows (D4): Manual order, then each key; choosing the chosen key flips its direction. */
function sortEntries(stageName: string, sort: SortChoice | null, onSort: (choice: SortChoice | null) => void): MenuEntry[] {
    const entries: MenuEntry[] = [
        {
            label: tr("kanbanBoard.sort.manual"),
            type: "radio",
            checked: !sort,
            onSelect: () => onSort(null),
            testId: "kanban-sort-manual",
        },
    ];
    for (const key of SORT_KEYS) {
        const active = sort?.key === key;
        entries.push({
            label: sortKeyLabel(key),
            type: "radio",
            checked: active,
            trailing:
                active && sort ? (
                    <i class={`fa-solid fa-arrow-${sort.dir === "asc" ? "up" : "down"} kanban-sort__arrow`} aria-hidden="true" />
                ) : undefined,
            onSelect: () => onSort(active && sort ? { key, dir: flipSortDir(sort.dir) } : { key, dir: DEFAULT_SORT_DIR[key] }),
            testId: `kanban-sort-${key}`,
        });
    }
    return entries;
}

/** The section head's sort control (D1–D4): a quiet icon button opening the sort menu; when a sort is on
 *  it takes the accent tone and shows the direction arrow, and its label names the current sort. */
function ColumnSortButton(props: {
    stageId: string;
    stageName: string;
    sort: SortChoice | null;
    onSort: (choice: SortChoice | null) => void;
}): JSX.Element {
    return (
        <span
            class="kanban-column__sort-slot"
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => {
                // In the narrow list the head is a fold button: the sort button's keys never fold it (D11).
                if (e.key === "Enter" || e.key === " ") e.stopPropagation();
            }}
        >
            <MenuTrigger
                items={sortEntries(props.stageName, props.sort, props.onSort)}
                aria-label={tr("kanbanBoard.sort.button", { name: props.stageName })}
                placement="bottom-end"
                testId={`kanban-sort-menu-${props.stageId}`}
            >
                <span class="kanban-column__sort-wrap">
                    <IconButton
                        icon="sort"
                        label={sortTip(props.stageName, props.sort)}
                        tone={props.sort ? "accent" : "quiet"}
                        class="kanban-column__sort"
                    />
                    <Show when={props.sort}>
                        {(sort) => (
                            <i
                                class={`fa-solid fa-arrow-${sort().dir === "asc" ? "up" : "down"} kanban-column__sort-dir`}
                                aria-hidden="true"
                            />
                        )}
                    </Show>
                </span>
            </MenuTrigger>
        </span>
    );
}

function ColumnCount(shown: { s: BoardState; stage: KanbanStage; count: number }) {
    const { s, stage } = shown;
    const { props, review, over } = s;
    // Review's load is said on the stage that shows Review, whatever it is called.
    const hasReview = stage.takes.includes("review");
    const more = () => {
        if (!hasReview) return [];
        const { specs, count, oldestMs } = review();
        return [
            ...(specs > 0 ? [tr("kanbanBoard.column.specs", { count: specs })] : []),
            ...(count > 0 ? [tr("kanbanBoard.collapsed.oldest", { age: formatAge(oldestMs) })] : []),
        ];
    };
    const hover = () => {
        const limit = hasReview && over() ? [tr("kanbanBoard.column.moreThan", { n: props.reviewLimit })] : [];
        return [...more(), ...limit].join(" · ") || undefined;
    };
    return (
        <span
            class="kanban-column__count"
            classList={{ "kanban-column__count--over": hasReview && over() }}
            {...tip(hover())}
        >
            {/* "60/20" only when this view holds them all: a search or a lane counts fewer than the board's load. */}
            <Show when={hasReview && over()} fallback={shown.count}>
                <Show
                    when={shown.count === props.reviewTotal}
                    fallback={
                        <>
                            <i class="fa-solid fa-triangle-exclamation" aria-hidden="true" /> {shown.count}
                        </>
                    }
                >
                    {`${shown.count}/${props.reviewLimit}`}
                </Show>
            </Show>
            <Show when={more().length > 0}>
                <span class="kanban-column__more">{` · ${more().join(" · ")}`}</span>
            </Show>
        </span>
    );
}

function card(s: BoardState, t: () => KanbanTask) {
    const { props } = s;
    return (
        <KanbanCard
            task={t()}
            now={props.now}
            agents={props.agents}
            colors={props.colors}
            onOpen={props.onOpen}
            oneRepository={props.oneRepository}
        />
    );
}

/** A waiting stage: one group per agent, each a drop target. A stage that shows Backlog always shows Anyone,
 *  so a card can be given to anyone; one that shows only Spec'd has only the groups it has. */
function WaitingList({ s, stage, keep }: { s: BoardState; stage: KanbanStage; keep: Keep }) {
    const { props, groups } = s;
    // Grouped once per board update, not once per group that reads it.
    const grouped = createMemo(() => groups(stage));
    return (
        <div class="kanban-column__list">
            {/* Keyed by the list itself, so a group and its drop target stay mounted when the board
                refreshes. Two agents can share a slug. A drop stores the list's id, or its slug when it has none. */}
            <For each={grouped().map((g) => g.id)}>
                {(id) => (
                    <Show when={grouped().find((g) => g.id === id)}>
                        {(g) => (
                            <BacklogGroupView
                                group={g()}
                                model={props.model}
                                now={props.now}
                                agents={props.agents}
                                colors={props.colors}
                                holding={props.holding}
                                onOpen={props.onOpen}
                                windowMin={s.windowMin()}
                                openId={keep()}
                                oneRepository={props.oneRepository}
                            />
                        )}
                    </Show>
                )}
            </For>
            <Show when={stage.takes.includes("backlog") && !grouped().some((g) => g.key === "")}>
                <BacklogGroupView
                    group={{ id: "", key: "", uid: "", label: tr("kanban.drawer.anyone"), agent: undefined, tasks: [] }}
                    model={props.model}
                    now={props.now}
                    agents={props.agents}
                    holding={props.holding}
                    onOpen={props.onOpen}
                />
            </Show>
        </div>
    );
}

function ColumnList(listProps: {
    s: BoardState;
    stage: KanbanStage;
    keep: Keep;
    finished: () => KanbanTask[];
    cancelled: () => KanbanTask[];
}) {
    const { s, stage, finished, cancelled } = listProps;
    const { props, showCancelled, setShowCancelled } = s;
    return (
        <div class="kanban-column__list">
            <Show when={stage.takes.includes("progress")}>
                <For each={props.untracked}>
                    {(a) => (
                        <UntrackedCard
                            agent={a}
                            onTrack={(ag) => void props.model.act({ action: "track", block_id: ag.block_id })}
                            onOpenAgent={(ag) => props.onOpenAgent(ag.block_id)}
                        />
                    )}
                </For>
            </Show>
            <WindowedList items={finished()} min={s.windowMin()} keep={listProps.keep()} keyOf={(t) => t.id} each={(t) => card(s, t)} />
            <Show when={isFinishedStage(stage) && props.model.hasOlderFinished?.()}>
                <Button
                    density="compact"
                    tone="quiet"
                    icon="chevron-down"
                    class="kanban-column__fold"
                    onClick={() => props.model.loadOlderFinished?.()}
                >
                    {tr("kanbanBoard.column.showOlder")}
                </Button>
            </Show>
            <Show when={cancelled().length > 0}>
                <Button
                    density="compact"
                    tone="quiet"
                    icon={showCancelled() ? "chevron-down" : "chevron-right"}
                    class="kanban-column__fold"
                    aria-expanded={showCancelled()}
                    onClick={() => setShowCancelled(!showCancelled())}
                >
                    {tr("kanbanBoard.column.cancelled", { n: cancelled().length })}
                </Button>
                <Show when={showCancelled()}>
                    <WindowedList items={cancelled()} min={s.windowMin()} keep={listProps.keep()} keyOf={(t) => t.id} each={(t) => card(s, t)} />
                </Show>
            </Show>
        </div>
    );
}
