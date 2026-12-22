// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban section's state (kanban-section.tsx): the model, the filters, the lanes and collapsed
// columns, the task that is open and the narrow layout, and what the board is made of from them. The
// hooks run in the order the section always ran them: the order they subscribe and register effects in
// is part of what the section does.

import { createEffect, createMemo, createSignal, onCleanup, onMount, type Accessor } from "solid-js";

import { useTick } from "@/app/hook/useTick";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { useAccountEpisodes } from "@/app/store/account-availability";
import { settingsAtom } from "@/app/store/config-signals";
import { revealBlock } from "@/app/util/reveal-block";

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
import { parseSort, sameSortStore, withSort, type SortChoice, type SortStore } from "./kanban-sort";
import { parseCollapsedStages, stagesOfBoard, toggleCollapsedStage, type KanbanStage } from "./kanban-stages";
import { sameStages } from "./kanban-stages-draft";
import { boardSlugOf, defaultSlugOf, infoOf, needsByBoard, resolveBoard, taskForOpenRequestAnywhere, tasksOnLiveBoards } from "./kanban-boards";
import { KanbanModel } from "./kanban-model";
import type { KanbanSectionProps } from "./kanban-props";
import { reportsTo, seatOf, taskReportsTo, useSeatIndex } from "./kanban-seats";
import type { KanbanBoard, KanbanStageCounts, KanbanTask } from "./kanban-types";

/** What the Kanban pane passes (kanban-props.ts); all but `visible` are optional, so the board also mounts alone. */
export type SectionProps = Pick<KanbanSectionProps, "visible"> & Partial<Omit<KanbanSectionProps, "visible">>;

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
 * The task the drawer shows: a card's, one a link or "Starts after" names, or a place restored from history.
 * A task outside the listed board (finished longer ago than its window) is fetched by id, refreshed on each
 * board read while open, and an id that cannot be fetched is reported and closes the drawer.
 */
function useOpenTask(props: SectionProps, model: KanbanModel, select: (slug: string) => void, board: () => KanbanBoard | null, selectedSlug: () => string) {
    const [openId, setOpenId] = createSignal<string | null>(null);
    // The task a link opened is `linked` until its drawer shows it (kanban-drawer.tsx): its card is marked and
    // its heading holds the pane's focus (SPEC_DEEP_LINK_FOCUS_2026_11_30.md, step 3).
    const [linked, setLinked] = createSignal<{ id: string; focus: boolean } | null>(null);
    // An opened task not in the listed board: the fetched row.
    const [fetchedTask, setFetchedTask] = createSignal<KanbanTask | null>(null);
    let askedKey: string | null = null;
    let requestAsked: string | null = null;
    const showTask = (task: KanbanTask, focus: boolean) => {
        const everything = model.everything();
        const slug = boardSlugOf(task, defaultSlugOf(everything));
        if (slug && slug !== selectedSlug()) select(slug);
        if (!everything || !taskForOpenRequestAnywhere(everything, task.id)) {
            askedKey = `${task.id}|${everything?.stamp ?? ""}`;
        }
        setFetchedTask(task);
        setOpenId(task.id);
        setLinked({ id: task.id, focus });
    };
    createEffect(() => {
        const request = props.openRequest;
        if (!request) {
            requestAsked = null;
            return;
        }
        const everything = model.everything();
        // Wait until the board has loaded: before that nothing is known to be missing.
        if (!everything) return;
        // A task's id, its ref (work#12), or its number as the operator sees it ("12": a link, agentmux://task/12),
        // on any board: the pane then shows that task's board.
        const task = taskForOpenRequestAnywhere(everything, request);
        if (task) {
            requestAsked = null;
            showTask(task, props.openFocus === true);
            props.onOpenHandled?.();
            return;
        }
        const key = `${request}|${everything.stamp ?? ""}`;
        if (requestAsked === key) return;
        requestAsked = key;
        void model.detail(request).then((d) => {
            if (requestAsked !== key || props.openRequest !== request) return;
            requestAsked = null;
            if (!d) {
                setFetchedTask(null);
                setOpenId(null);
                setLinked(null);
                props.onOpenHandled?.();
                return;
            }
            showTask(d.task, props.openFocus === true);
            props.onOpenHandled?.();
        });
    });
    createEffect(() => {
        const id = openId();
        const everything = model.everything();
        if (!id || !everything) return;
        const listed = taskForOpenRequestAnywhere(everything, id);
        if (listed) {
            const slug = boardSlugOf(listed, defaultSlugOf(everything));
            if (slug && slug !== selectedSlug()) select(slug);
            if (fetchedTask() && fetchedTask()?.id !== id) setFetchedTask(null);
            return;
        }
        // A fetched task is outside the listed board and doesn't update from it, so a new board read fetches it
        // again while it stays open.
        const key = `${id}|${everything.stamp ?? ""}`;
        if (askedKey === key) return;
        askedKey = key;
        void model.detail(id).then((d) => {
            if (askedKey !== key || openId() !== id) return;
            if (!d) {
                askedKey = null;
                setFetchedTask(null);
                setOpenId(null);
                return;
            }
            const slug = boardSlugOf(d.task, defaultSlugOf(model.everything()));
            if (slug && slug !== selectedSlug()) select(slug);
            setFetchedTask(d.task);
        });
    });
    const openTask = () => {
        const id = openId();
        if (!id) return null;
        return (
            (board()?.tasks ?? []).find((t) => t.id === id) ??
            taskForOpenRequestAnywhere(model.everything(), id) ??
            (fetchedTask()?.id === id ? fetchedTask() : null)
        );
    };
    return { setOpenId, linked, setLinked, openTask, open: (t: KanbanTask) => setOpenId(t.id) };
}

/** The Kanban section's state: everything its markup reads, and what it does. */
export function createKanbanSection(props: SectionProps) {
    const { wanted, select } = useSelectedBoard(props);
    const model = useBoardModel(props, wanted);
    // The stages of the board shown (its own set, or the default eight).
    // Equal sets keep the same objects, so a refresh that changed nothing doesn't remount the board's columns.
    const stages = createMemo(
        () => {
            const everything = model.everything();
            const boards = everything?.boards ?? [];
            return stagesOfBoard(infoOf(boards, resolveBoard(boards, wanted(), defaultSlugOf(everything))));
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
    // The shared 10 s tick stops while the window is hidden and keeps running while watched (attention's
    // contract); the cards memoize their age text/tooltip so an unchanged card does no DOM work on a tick.
    const tick = useTick(10_000);
    const { bindContainer, narrow } = useNarrow();
    const now = () => (tick(), Date.now());
    const [query, setQuery] = createSignal("");
    const [repo, setRepo] = createSignal("");
    // The "waits on" filter (kanban-columns WAITS_FILTERS): cards by what their open pull requests wait on.
    const [ownWaits, setOwnWaits] = createSignal("");
    const waits = () => props.waits ?? ownWaits();
    const setWaits = (w: string) => (props.onWaits ? props.onWaits(w) : setOwnWaits(w));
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

    const board = () => model.board();
    const boards = () => model.everything()?.boards ?? [];
    const defaultSlug = () => defaultSlugOf(model.everything());
    const selectedSlug = () => resolveBoard(boards(), wanted(), defaultSlug());
    const selectedInfo = () => infoOf(boards(), selectedSlug());
    const { setOpenId, linked, setLinked, openTask, open } = useOpenTask(props, model, select, board, selectedSlug);

    const { stageSorts, setSort } = useSorts(props, selectedSlug);
    const stageCounts = useStageCounts(model, selectedSlug, () => props.visible);
    const episodes = useAccountEpisodes();
    const needsOn = createMemo(() => needsByBoard(model.everything(), episodes()));
    // An archived board is read-only: no new tasks.
    const readOnly = () => selectedInfo()?.archived === true;
    const agents = () => board()?.agents ?? [];
    const repos = createMemo(() => [...new Set((board()?.tasks ?? []).map((t) => t.card.repo).filter(Boolean))].sort());
    const tasks = createMemo(() =>
        (board()?.tasks ?? []).filter(
            (t) =>
                (!repo() || t.card.repo === repo()) &&
                matchesWaits(t.card, waits()) &&
                matchesQuery(t, query()) &&
                taskReportsTo(seats(), t, lead())
        )
    );
    const holding = (agent: string) =>
        (board()?.tasks ?? []).find((t) => (t.state === "claimed" || t.state === "blocked") && t.claimed_by === agent);
    const untracked = createMemo(() =>
        showUntracked()
            ? untrackedAgents(agents(), board()?.tasks ?? []).filter((a) =>
                  reportsTo(seatOf(seats(), a.uid, a.name), lead())
              )
            : []
    );
    const laneList = createMemo(() => repoLanes(tasks()));
    // The soft limit is on the board's whole Review column: every lane's, and those a filter hides.
    const reviewTotal = createMemo(() => (board()?.tasks ?? []).filter((t) => columnOf(t) === "review").length);
    // "Go to this agent": the pane's owner may place it (`onOpenAgent`); on its own, the agent is revealed where it is.
    const openAgent = (blockId: string) =>
        props.onOpenAgent ? props.onOpenAgent(blockId) : void revealBlock(blockId, { source: "kanban" });

    return {
        model, bindContainer, narrow, now,
        query, setQuery, repo, setRepo, waits, setWaits, lead, setLead, showUntracked, setShowUntracked,
        boards, defaultSlug, selectedSlug, selectedInfo, selectBoard: select, needsOn, readOnly, managing, setManaging,
        stages, adding, setAdding, setOpenId, lanes, setLanes, collapsed, toggleColumn, stageSorts, setSort, folded, fold, reviewLimit, stageCounts,
        board, agents, repos, tasks, openTask, holding, untracked, laneList, reviewTotal, open, openAgent,
        linked, setLinked,
    };
}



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
    onMount(() => {
        const iv = setInterval(() => {
            if (visible()) setPoked((n) => n + 1);
        }, 15_000);
        onCleanup(() => clearInterval(iv));
    });
    createEffect(() => {
        const board = slug();
        model.everything()?.stamp;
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
                if (live && res.board === board) setCounts(res);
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
