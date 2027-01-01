// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban section's state (kanban-section.tsx): the model, the filters, the lanes and collapsed
// columns, the task that is open and the narrow layout, and what the board is made of from them. The
// hooks run in the order the section always ran them: the order they subscribe and register effects in
// is part of what the section does.

import { createEffect, createMemo, createSignal, onCleanup, onMount, type Accessor, untrack, on } from "solid-js";

import { useTick } from "@/app/hook/useTick";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { useAccountEpisodes } from "@/app/store/account-availability";
import { settingsAtom } from "@/app/store/config-signals";
import { revealBlock } from "@/app/util/reveal-block";
import { afterTypingPause, createAfterTypingPause } from "@/app/view/agent/typing-pace";

import {
    columnOf,
    KANBAN_NARROW_PX,
    matchesQuery,
    matchesWaits,
    needsCountOf,
    repoLanes,
    reviewLimitOf,
    untrackedAgents,
} from "./kanban-columns";
import { useShownNow } from "./kanban-shown-clock";
import { parseSort, sameSortStore, withSort, type SortChoice, type SortStore } from "./kanban-sort";
import { parseCollapsedStages, stagesOfBoard, toggleCollapsedStage, type KanbanStage } from "./kanban-stages";
import { sameStages } from "./kanban-stages-draft";
import { useEpics, useKanbanView, type KanbanViewName } from "./kanban-epics";
import { boardSlugOf, defaultSlugOf, infoOf, needsByBoard, resolveBoard, taskForOpenRequestAnywhere, tasksOnLiveBoards } from "./kanban-boards";
import { KanbanModel } from "./kanban-model";
import type { KanbanSectionProps } from "./kanban-props";
import { reportsTo, seatOf, taskReportsTo, useSeatIndex } from "./kanban-seats";
import type { KanbanAgent, KanbanBoard, KanbanStageCounts, KanbanTask } from "./kanban-types";

/** What the Kanban pane passes (kanban-props.ts); all but `visible` are optional, so the board also mounts alone. */
export type SectionProps = Pick<KanbanSectionProps, "visible"> & Partial<Omit<KanbanSectionProps, "visible">>;

/** The same things in the same order. */
const sameItems = <T,>(a: readonly T[], b: readonly T[]): boolean => a.length === b.length && a.every((x, i) => x === b[i]);

/** A list made from the board, which changes only when what is in it does. */
const listMemo = <T,>(make: () => T[]) => createMemo<T[]>(make, [], { equals: sameItems });

const NO_AGENTS: KanbanAgent[] = [];

/** The model, followed while the pane is shown, and the Needs-you count it gives the pane. */
function useBoardModel(props: SectionProps, selected: () => string | null): KanbanModel {
    const model = new KanbanModel(selected);
    onCleanup(() => model.dispose());
    createEffect(() => model.setVisible(props.visible));
    // An account episode counts once (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §6.2).
    const accountEpisodes = useAccountEpisodes();
    // The title counts every board that isn't archived, not only the one shown.
    createEffect(() => props.onNeedsCount?.(needsCountOf(tasksOnLiveBoards(model.everything()), accountEpisodes()) + accountEpisodes().length));
    return model;
}

/**
 * The narrow layout (SPEC_KANBAN_STAGES_COLOURS_AND_NARROW_VIEW_2026_10_23.md §8): this section's own width
 * at KANBAN_NARROW_PX or less, as `kanban.scss`'s container query; the board folds Merged and Released.
 * The section is the named container (`.kanban-container`), so the pane needs no knowledge of it.
 */
function useNarrow() {
    let container: HTMLDivElement | undefined;
    const [narrow, setNarrow] = createSignal(false);
    onMount(() => {
        if (!container) return;
        const observer = new ResizeObserver(([entry]) => setNarrow(entry.contentRect.width <= KANBAN_NARROW_PX));
        observer.observe(container);
        onCleanup(() => observer.disconnect());
    });
    return { bindContainer: (el: HTMLDivElement) => (container = el), narrow };
}

/**
 * Stages collapsed to a strip: the pane's (it survives a restart), or this section's own when it
 * mounts alone. A choice shows at once and holds until the pane's meta says the same (or a few seconds
 * pass), so two clicks in a row, or a slow write, don't undo each other. The stored ids may name stages
 * of other boards; they are kept as they are and only the shown board's are read.
 */
function useCollapsedColumns(
    props: SectionProps,
    stages: () => readonly KanbanStage[],
    focusStage: () => string | null = () => null,
    stagesReady: () => boolean = () => true
) {
    const [ownCollapsed, setOwnCollapsed] = createSignal<string[]>([]);
    const [pending, setPending] = createSignal<string[] | null>(null);
    const stored = () => pending() ?? props.collapsed ?? ownCollapsed();
    const collapsed = () => parseCollapsedStages(stored(), stages());
    // A focus-stage request (the Factory pane's stage click): show that stage alone, once. Applied
    // through the same pending + pane-meta path as a toggle, then the request is cleared.
    let focusedFor: string | null = null;
    createEffect(() => {
        const source = focusStage();
        const list = stages();
        // Clearing the request re-arms it, so asking for the same stage again narrows to it again.
        if (!source) focusedFor = null;
        if (!source || list.length === 0 || focusedFor === source) return;
        // Until the shown board's own info has loaded, `stages()` is the default eight: applying now
        // would collapse by the wrong stage ids and clear a request that should narrow the real board.
        if (!stagesReady()) return;
        const stage = list.find((s) => s.takes.includes(source as KanbanStage["takes"][number]));
        if (!stage) return;
        focusedFor = source;
        const only = list.map((s) => s.id).filter((id) => id !== stage.id);
        setPending(only);
        if (props.onCollapsed) props.onCollapsed(only);
        else setOwnCollapsed(only);
        props.onFocusStageApplied?.();
    });
    createEffect(() => {
        const mine = pending();
        if (mine && props.collapsed?.join() === mine.join()) setPending(null);
    });
    let pendingTimer: number | undefined;
    onCleanup(() => window.clearTimeout(pendingTimer));
    const toggleColumn = (id: string) => {
        const next = toggleCollapsedStage(stored(), stages(), id);
        if (!props.onCollapsed) return setOwnCollapsed(next);
        setPending(next);
        window.clearTimeout(pendingTimer);
        pendingTimer = window.setTimeout(() => setPending(null), 3000);
        props.onCollapsed(next);
    };
    return { collapsed, toggleColumn };
}

/**
 * A section's sort choice (`kanban:sort`; SPEC_KANBAN_SECTION_SORT_2026_12_20.md D9): the pane's, or this
 * section's own when it mounts alone. A choice shows at once and holds until the pane's meta says the same
 * (or a few seconds pass), as the collapsed columns do. Entries of other boards and stages are kept.
 */
function useSorts(props: SectionProps, board: () => string) {
    const [own, setOwn] = createSignal<SortStore>({});
    const [pending, setPending] = createSignal<SortStore | null>(null);
    const stored = () => pending() ?? (props.onSort ? (props.sorts ?? {}) : own());
    const stageSorts = createMemo(() => parseSort(stored(), board()));
    createEffect(() => {
        const mine = pending();
        if (mine && sameSortStore(props.sorts, mine)) setPending(null);
    });
    let timer: number | undefined;
    onCleanup(() => window.clearTimeout(timer));
    const setSort = (stageId: string, choice: SortChoice | null) => {
        const next = withSort(stored(), board(), stageId, choice);
        if (!props.onSort) return setOwn(next);
        setPending(next);
        window.clearTimeout(timer);
        timer = window.setTimeout(() => setPending(null), 3000);
        props.onSort(next);
    };
    return { stageSorts, setSort };
}

/** The lanes folded to their head, by repository. */
function useFoldedLanes() {
    const [folded, setFolded] = createSignal<ReadonlySet<string>>(new Set());
    const fold = (repo: string) =>
        setFolded((f) => {
            const next = new Set(f);
            if (!next.delete(repo)) next.add(repo);
            return next;
        });
    return { folded, fold };
}

/**
 * The board the pane shows (`kanban:board`, by slug; the default board when none): the pane's, or this
 * section's own when it mounts alone. A choice shows at once and holds until the pane's meta says the same
 * (or a few seconds pass), as the collapsed columns do.
 */
function useSelectedBoard(props: SectionProps) {
    const [own, setOwn] = createSignal<string | null>(null);
    const [pending, setPending] = createSignal<string | null>(null);
    const wanted = () => pending() ?? (props.onBoard ? (props.board ?? null) : own());
    createEffect(() => {
        const mine = pending();
        if (mine && props.board === mine) setPending(null);
    });
    let timer: number | undefined;
    onCleanup(() => window.clearTimeout(timer));
    const select = (slug: string) => {
        if (!props.onBoard) return setOwn(slug);
        setPending(slug);
        window.clearTimeout(timer);
        timer = window.setTimeout(() => setPending(null), 3000);
        props.onBoard(slug);
    };
    return { wanted, select };
}

/**
 * The task of the open card: the listed one, else one read by id. A task finished over a week ago is in no list,
 * and a task can leave the list while its card is open; the card shows either, as last read.
 */
function useOpenTask(model: KanbanModel, board: () => KanbanBoard | null, openId: () => string | null) {
    const [read, setRead] = createSignal<KanbanTask | null>(null);
    const listed = () => (board()?.tasks ?? []).find((t) => t.id === openId()) ?? null;
    // On some board, shown or not.
    const anywhere = createMemo(() => !!model.everything()?.tasks.some((t) => t.id === openId()));
    const loaded = createMemo(() => !!model.everything());
    const stamp = createMemo(() => model.everything()?.stamp);
    createEffect(() => {
        const task = listed();
        if (task) setRead(task);
    });
    createEffect(() => {
        const id = openId();
        stamp(); // read again after a change
        if (!id || !loaded() || anywhere()) return;
        let live = true;
        onCleanup(() => (live = false));
        // A task that can't be read is gone: `detail` says why, and the card closes.
        void model.detail(id).then((d) => live && setRead(d?.task ?? null));
    });
    const openTask = () => listed() ?? (!anywhere() && read()?.id === openId() ? read() : null);
    return { openTask, remember: setRead };
}

/**
 * Opened from elsewhere: show the task once the board has it, then clear the request. The task a link opened is
 * `linked` until its drawer shows it (kanban-drawer.tsx): its card is marked and its heading holds the pane's focus
 * (SPEC_DEEP_LINK_FOCUS_2026_11_30.md, step 3).
 */
function useOpenRequest(
    props: SectionProps,
    model: KanbanModel,
    select: (slug: string) => void,
    setOpenId: (id: string | null) => void,
    remember: (task: KanbanTask) => void
) {
    const [linked, setLinked] = createSignal<{ id: string; focus: boolean } | null>(null);
    // The request being read by name, so a board refresh doesn't ask again.
    let asking: string | null = null;
    const show = (task: KanbanTask) => {
        asking = null;
        model.dismissError();
        select(boardSlugOf(task, defaultSlugOf(model.everything())));
        remember(task);
        setOpenId(task.id);
        setLinked({ id: task.id, focus: props.openFocus === true });
        props.onOpenHandled?.();
    };
    createEffect(() => {
        const request = props.openRequest;
        // A task's id, its ref (work#12), or its number as the operator sees it ("12": a link, agentmux://task/12),
        // on any board: the pane then shows that task's board.
        const everything = model.everything();
        const task = request ? taskForOpenRequestAnywhere(everything, request) : undefined;
        if (task) return untrack(() => show(task));
        if (!request || !everything || asking === request) return;
        // No list holds it (finished over a week ago, or gone): ask for it by name.
        asking = request;
        void model.detail(request).then((d) => {
            if (asking !== request || props.openRequest !== request) return;
            if (d) return show(d.task);
            // `detail` has said why.
            asking = null;
            props.onOpenHandled?.();
        });
    });
    return { linked, setLinked };
}

/** Opening another task makes a failed open of the last one moot; its red line goes with the new card. */
function taskOpeners(model: KanbanModel, setOpenId: (id: string | null) => void) {
    const openById = (id: string) => {
        model.dismissError();
        setOpenId(id);
    };
    return { openById, open: (t: KanbanTask) => openById(t.id) };
}

/** The "waits on" filter (kanban-columns WAITS_FILTERS): cards by what their open pull requests wait on. */
function useWaitsFilter(props: SectionProps) {
    const [own, setOwn] = createSignal("");
    const waits = () => props.waits ?? own();
    const setWaits = (w: string) => (props.onWaits ? props.onWaits(w) : setOwn(w));
    return { waits, setWaits };
}

/** How many tasks wait for the operator on each board; the same counts again change nothing. */
function useNeedsByBoard(model: KanbanModel) {
    const episodes = useAccountEpisodes();
    return createMemo(() => needsByBoard(model.everything(), episodes()), {}, {
        equals: (a, b) => JSON.stringify(a) === JSON.stringify(b),
    });
}

/** The board's agents and the colours of those not here, each changing only when it does. */
function boardAgents(board: () => KanbanBoard | null) {
    return {
        agents: createMemo(() => board()?.agents ?? NO_AGENTS),
        agentColors: createMemo(() => board()?.agent_colors),
    };
}

/** The stages of the board the columns show, and whether its own info has loaded. */
function useShownStages(
    model: KanbanModel,
    wanted: () => string | null,
    pickedEpic: () => unknown,
    epicBoard: () => string | null
) {
    // The stages of the board shown (its own set, or the default eight).
    // Equal sets keep the same objects, so a refresh that changed nothing doesn't remount the board's columns.
    const stages = createMemo(
        () => {
            const everything = model.everything();
            const boards = everything?.boards ?? [];
            // An epic on several boards is shown in the default stages, which every task has a place in.
            const shown = pickedEpic() ? (epicBoard() ?? "") : resolveBoard(boards, wanted(), defaultSlugOf(everything));
            return stagesOfBoard(infoOf(boards, shown));
        },
        undefined,
        { equals: sameStages }
    );
    // Whether the shown board's own info has loaded (until then `stages` above is the default eight).
    // An answer carrying no board list has nothing more to wait for: its stages are the defaults either way.
    const stagesReady = createMemo(() => {
        const everything = model.everything();
        if (!everything) return false;
        const boards = everything.boards;
        if (!boards) return true;
        return infoOf(boards, resolveBoard(boards, wanted(), defaultSlugOf(everything))) !== undefined;
    });
    return { stages, stagesReady };
}

/** The Kanban section's state: everything its markup reads, and what it does. */
export function createKanbanSection(props: SectionProps) {
    const { wanted, select } = useSelectedBoard(props);
    const model = useBoardModel(props, wanted);
    const [openId, setOpenId] = createSignal<string | null>(null);
    const views = useEpicViews(props, model, useWaitsFilter(props), () => setOpenId(null));
    const { waits, pickedEpic, epicTasks, epicBoard } = views;
    const { stages, stagesReady } = useShownStages(model, wanted, pickedEpic, epicBoard);
    // The shared 10 s tick stops while the window is hidden and keeps running while watched (attention's
    // contract), waits while the person types, and is not read while the pane is hidden. The cards memoize their age
    // text and make their tooltip again only when it changes, so an unchanged card costs next to nothing on a tick.
    const visible = () => props.visible;
    const now = useShownNow(createAfterTypingPause(useTick(10_000)), visible);
    const { bindContainer, narrow } = useNarrow();
    const [query, setQuery] = createSignal("");
    const [repo, setRepo] = createSignal("");
    // "Reports to …" (SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md §4): the owner's seat names its lead.
    const [lead, setLead] = createSignal("");
    const seats = useSeatIndex();
    const [showUntracked, setShowUntracked] = createSignal(true);
    const [adding, setAdding] = createSignal(false);
    // The panel that creates and manages boards (a panel, never a modal).
    const [managing, setManaging] = createSignal<false | "new" | "manage" | "prs">(false);

    const [ownLanes, setOwnLanes] = createSignal(false);
    const lanes = () => props.lanes ?? ownLanes();
    const setLanes = (on: boolean) => (props.onLanes ? props.onLanes(on) : setOwnLanes(on));
    const { collapsed, toggleColumn } = useCollapsedColumns(props, stages, () => props.focusStage ?? null, stagesReady);
    const { folded, fold } = useFoldedLanes();
    const reviewLimit = () => reviewLimitOf(settingsAtom() as unknown as Record<string, unknown>);

    // An opened epic's tasks are on any board, so what looks a task up then looks in all of them.
    const looked = () => (pickedEpic() ? model.everything() : model.board());
    const { openTask, remember } = useOpenTask(model, looked, openId);
    const { linked, setLinked } = useOpenRequest(props, model, select, setOpenId, remember);

    const board = () => model.board();
    const boards = () => model.everything()?.boards ?? [];
    const defaultSlug = () => defaultSlugOf(model.everything());
    const selectedSlug = createMemo(() => resolveBoard(boards(), wanted(), defaultSlug()));
    const selectedInfo = () => infoOf(boards(), selectedSlug());
    const { stageSorts, setSort } = useSorts(props, selectedSlug);
    const stageCounts = useStageCounts(model, selectedSlug, visible);
    const needsOn = useNeedsByBoard(model);
    // An archived board is read-only: no new tasks.
    const readOnly = () => selectedInfo()?.archived === true;
    const { agents, agentColors } = boardAgents(board);
    // What the columns are drawn from: the board's tasks, or the picked epic's from whichever boards.
    const inView = () => epicTasks() ?? board()?.tasks ?? [];
    const repos = listMemo(() => [...new Set(inView().map((t) => t.card.repo).filter(Boolean))].sort());
    // Tasks with no repository count as one of their own: hiding the name must not make them look alike.
    const oneRepository = () => new Set(inView().map((t) => t.card.repo || "")).size < 2;
    const tasks = listMemo(() =>
        inView().filter(
            (t) =>
                (!repo() || t.card.repo === repo()) &&
                matchesWaits(t.card, waits()) &&
                matchesQuery(t, query()) &&
                taskReportsTo(seats(), t, lead())
        )
    );
    const holding = holdingOn(looked);
    const untracked = listMemo(() =>
        // Untracked work is no task's, so no epic's.
        showUntracked() && !pickedEpic()
            ? untrackedAgents(agents(), board()?.tasks ?? []).filter((a) =>
                  reportsTo(seatOf(seats(), a.uid, a.name), lead())
              )
            : []
    );
    const laneList = createMemo(() => repoLanes(tasks()));
    // The soft limit is on the board's whole Review column: every lane's, and those a filter hides. An opened epic's
    // columns are no board's, so it has none.
    const reviewTotal = createMemo(() =>
        pickedEpic() ? 0 : (board()?.tasks ?? []).filter((t) => columnOf(t) === "review").length
    );
    const { openById, open } = taskOpeners(model, setOpenId);
    // "Go to this agent": the pane's owner may place it (`onOpenAgent`); on its own, the agent is revealed where it is.
    const openAgent = (blockId: string) =>
        props.onOpenAgent ? props.onOpenAgent(blockId) : void revealBlock(blockId, { source: "kanban" });

    return {
        model, bindContainer, narrow, now, visible,
        query, setQuery, repo, setRepo, lead, setLead, showUntracked, setShowUntracked,
        boards, defaultSlug, selectedSlug, selectedInfo, selectBoard: select, needsOn, readOnly, managing, setManaging,
        stages, adding, setAdding, openId, setOpenId, lanes, setLanes, collapsed, toggleColumn, stageSorts, setSort, folded, fold, reviewLimit, stageCounts,
        board, agents, agentColors, repos, oneRepository, tasks, openTask, openById, holding, untracked, laneList, reviewTotal, open, openAgent,
        linked, setLinked,
        ...views,
    };
}

/** Tasks or Epics, the opened epic, its filter, and what takes the pane back to Tasks. */
function useEpicViews(
    props: SectionProps,
    model: KanbanModel,
    pane: ReturnType<typeof useWaitsFilter>,
    closeDrawer: () => void
) {
    const epics = useEpics(model.reads, () => props.visible);
    const { view, setView: pickView, showTasks } = useKanbanView(epics, () => props.view, (v) => props.onView?.(v));
    const picked = usePickedEpic(model, epics);
    // The filter is the Tasks view's: left set, the next request for it would change nothing.
    const setView = (next: KanbanViewName) => {
        if (next === "epics" && pane.waits()) pane.setWaits("");
        // A task's drawer would lie over the list.
        if (next === "epics") closeDrawer();
        pickView(next);
    };
    // An opened epic filters for itself and never writes the pane's, so a change of `props.waits` is from outside.
    const [epicWaits, setEpicWaits] = createSignal("");
    const waits = () => (picked.pickedEpic() ? epicWaits() : pane.waits());
    const setWaits = (w: string) => void (picked.pickedEpic() ? setEpicWaits(w) : pane.setWaits(w));
    const pickEpic = (num: number | null) => {
        setEpicWaits("");
        if (num === null) closeDrawer();
        picked.pickEpic(num);
    };
    useBoardRequests(props, () => {
        showTasks();
        picked.pickEpic(null);
    });
    const [addingEpic, setAddingEpic] = createSignal(false);
    // The list is unmounted while an epic is open, and comes back where it was.
    const listAt = { top: 0 };
    return { epics, view, setView, ...picked, pickEpic, waits, setWaits, addingEpic, setAddingEpic, listAt };
}

/** A link or an open that names a task, a board, a stage or a filter shows the Tasks view, out of any epic. */
function useBoardRequests(props: SectionProps, leave: () => void) {
    const asked = createMemo(() => [props.openRequest, props.focusStage, props.waits].map((v) => v ?? "").join(""));
    createEffect(on(asked, (what) => what && leave()));
    // The board is picked in the Tasks view alone, so a change of it while in Epics came from outside.
    const board = createMemo(() => props.board);
    createEffect(on(board, () => leave(), { defer: true }));
}

/** The epic whose tasks the columns show, if one was opened. It is a step into Epics, so the view used last stays. */
function usePickedEpic(model: KanbanModel, epics: ReturnType<typeof useEpics>) {
    const [picked, setPicked] = createSignal<number | null>(null);
    const pickedEpic = createMemo(() => epics.epics()?.find((e) => e.num === picked()) ?? null);
    const epicTasks = createMemo(() => {
        const epic = pickedEpic();
        if (!epic) return null;
        const ids = new Set(epic.task_ids);
        return (model.everything()?.tasks ?? []).filter((t) => ids.has(t.id));
    });
    /** The one board its tasks are on, or null when they are on several. */
    const epicBoard = createMemo(() => {
        const def = defaultSlugOf(model.everything());
        const on = new Set((epicTasks() ?? []).map((t) => boardSlugOf(t, def)));
        return on.size === 1 ? [...on][0] : null;
    });
    return { pickedEpic, pickEpic: setPicked, epicTasks, epicBoard };
}

/** The lookup of the task an agent is busy on (claimed or blocked). `agent` is a list's id when it has one, else its slug. */
const holdingOn = (board: () => KanbanBoard | null) => (agent: string) =>
    (board()?.tasks ?? []).find(
        (t) => (t.state === "claimed" || t.state === "blocked") && (t.claimed_by_uid === agent || t.claimed_by === agent)
    );

/** Everything an answer carries but the time it was made at. */
export const sameCounts = (a: KanbanStageCounts, b: KanbanStageCounts): boolean =>
    JSON.stringify({ ...a, now: 0 }) === JSON.stringify({ ...b, now: 0 });

/** The counted strip's numbers, from srv's short counts answer. Refetched when the followed board
 *  changes (its stamp moves — already gated on visibility and coalesced by the shared follower, so
 *  no second subscription of our own), when the board shown changes, and on a slow poll while
 *  visible, which also bounds holder-state drift the queue event may not carry. Changing board
 *  clears the counts at once, and an answer for another board is ignored, so a failed read never
 *  leaves another board's numbers above this board's columns. */
function useStageCounts(model: KanbanModel, slug: () => string, visible: () => boolean): Accessor<KanbanStageCounts | null> {
    const [counts, setCounts] = createSignal<KanbanStageCounts | null>(null);
    const [poked, setPoked] = createSignal(0);
    let shownFor: string | null = null;
    let held: (() => void) | null = null;
    onMount(() => {
        const iv = setInterval(() => {
            held?.();
            held = visible() ? afterTypingPause(() => setPoked((n) => n + 1)) : null;
        }, 15_000);
        onCleanup(() => {
            clearInterval(iv);
            held?.();
        });
    });
    // A board read again with nothing changed in it is no reason to count again. The stamp is the newest task's time,
    // so a task removed moves only the number of them.
    const moved = createMemo(() => `${model.everything()?.stamp}:${model.everything()?.tasks.length}`);
    createEffect(() => {
        const board = slug();
        moved();
        poked();
        if (!visible() || !board) return;
        if (shownFor !== board) {
            shownFor = board;
            setCounts(null);
        }
        let live = true;
        void Promise.resolve()
            .then(() => RpcApi.KanbanStageCountsCommand(TabRpcClient, { board }))
            .then((res) => {
                // The same counts again (only `now` differs) leave the strip as it is.
                if (live && res.board === board) setCounts((old) => (old && sameCounts(old, res) ? old : res));
            })
            .catch(() => undefined);
        onCleanup(() => {
            live = false;
        });
    });
    return counts;
}

/** What the section's markup reads. */
export type KanbanSectionState = ReturnType<typeof createKanbanSection>;
