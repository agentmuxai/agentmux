// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which Kanban task each agent pane holds, for other views (the Swarm's rows) to show and link to
// (SPEC_WARDEN_KANBAN_2026_10_20.md §6.14), and how many tasks need the operator, for the widget-bar
// Kanban button's badge (§6.13). The chips follow the shared board while mounted; the badge and status bar ask srv
// only for `counts_only`, so a window with no Kanban open no longer fetches every task to show a number.

import { createSignal, onCleanup, Show, type Accessor, type JSX } from "solid-js";

import { sayIfNotOpened } from "@/app/element/link-failed";
import { Button } from "@/app/element/ui";
import { t as tr } from "@/app/i18n/i18n";
import { useAccountEpisodes } from "@/app/store/account-availability";
import { openKanbanTask } from "@/app/util/open-kanban-task";

import { viewOfBoard } from "./kanban-boards";
import { needsCountFromCounts, followCounts } from "./kanban-counts";
import { followBoard } from "./kanban-follow";
import type { KanbanBoard, KanbanNeedsCounts, KanbanTask } from "./kanban-types";

import "./kanban-held.scss";

interface HeldTask {
    id: string;
    num: number;
    title: string;
    state: string;
    /** Waiting on the operator: the agent asked through the task, or a question waits in its pane. */
    waiting: boolean;
}

const POLL_MS = 30_000;

/** Each agent pane's task: claimed, or blocked on a question, by the agent registered on that block. */
export function heldByBlock(board: KanbanBoard): Map<string, HeldTask> {
    const out = new Map<string, HeldTask>();
    for (const t of board.tasks) {
        if (t.state !== "claimed" && t.state !== "blocked") continue;
        const agent =
            t.holder ??
            board.agents.find((a) => (t.claimed_by_uid ? a.uid === t.claimed_by_uid : a.name === t.claimed_by)) ??
            null;
        if (!agent) continue;
        const prev = out.get(agent.block_id);
        // An agent holding several: the one that moved last.
        if (!prev || t.updated_at > (board.tasks.find((x) => x.id === prev.id)?.updated_at ?? 0)) {
            out.set(agent.block_id, {
                id: t.id,
                num: t.card.num,
                title: t.title,
                state: t.state,
                waiting: t.state === "blocked" || agent.state === "waiting",
            });
        }
    }
    return out;
}

const [held, setHeld] = createSignal<Map<string, HeldTask>>(new Map());
const [needsCounts, setNeedsCounts] = createSignal<KanbanNeedsCounts | null>(null);
let users = 0;
let unfollow: (() => void) | null = null;
let needsUsers = 0;
let unfollowNeeds: (() => void) | null = null;

function start(): void {
    unfollow = followBoard({
        // The default board's tasks, as the answer for one board used to be: the chips are about it.
        // A failed read (an older srv, or none yet) leaves the chips as they were.
        onBoard: (everything) => {
            const board = viewOfBoard(everything, null) ?? everything;
            setHeld(heldByBlock(board));
        },
        pollMs: POLL_MS,
    });
}

function stop(): void {
    unfollow?.();
    unfollow = null;
}

/** Keeps the shared board current while the calling component is mounted. */
function follow(): void {
    if (users++ === 0) start();
    onCleanup(() => {
        if (--users === 0) stop();
    });
}

/** The task this agent pane holds, kept current while the caller is mounted. */
function useHeldTask(blockId: () => string): Accessor<HeldTask | null> {
    follow();
    return () => held().get(blockId()) ?? null;
}

function startNeeds(): void {
    unfollowNeeds = followCounts({
        onCounts: (counts) => setNeedsCounts(counts),
        pollMs: POLL_MS,
    });
}

function stopNeeds(): void {
    unfollowNeeds?.();
    unfollowNeeds = null;
}

/** The Needs-you count only: no board fetch or full follower while a badge or the status bar is mounted. */
function followNeeds(): void {
    if (needsUsers++ === 0) startNeeds();
    onCleanup(() => {
        if (--needsUsers === 0) stopNeeds();
    });
}

/** How many tasks need the operator (the same count as the Kanban pane's title), kept current while the
 *  caller is mounted. An account episode counts once per account, however many agents it holds
 *  (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §6.2); its `agent_ids` and `block_ids` say which holders it
 *  covers, so the Needs-you reason for a stuck task (#1847) skips those holders instead of counting them
 *  again. */
export function useKanbanNeeds(): Accessor<number> {
    followNeeds();
    const episodes = useAccountEpisodes();
    return () => needsCountFromCounts(needsCounts(), episodes());
}

/** The tasks {@link useKanbanNeeds} counts, for the status bar's tasks panel while it is open. Null until srv answers,
 *  from a srv that only counts, and after a failed read. */
export function useKanbanNeedRows(): Accessor<KanbanTask[] | null> {
    const [rows, setRows] = createSignal<KanbanTask[] | null>(null);
    onCleanup(
        followCounts({
            wantsTasks: true,
            pollMs: POLL_MS,
            onCounts: (counts, tasks) => {
                setNeedsCounts(counts);
                setRows(tasks);
            },
            onError: () => setRows(null),
        })
    );
    return rows;
}

/** "#12 Write the spec" under an agent in the Swarm; opens the task on the Kanban. */
export function HeldTaskChip(props: { blockId: string; id?: string }): JSX.Element {
    const task = useHeldTask(() => props.blockId);
    return (
        <Show when={task()}>
            {(t) => (
                <Button
                    id={props.id}
                    density="compact"
                    tone={t().waiting ? "attention" : "quiet"}
                    icon="table-columns"
                    class="kanban-held-chip"
                    title={
                        t().waiting
                            ? tr("kanbanBoard.held.waitingTip", { num: String(t().num), title: t().title })
                            : tr("kanbanBoard.held.onTaskTip", { num: String(t().num), title: t().title })
                    }
                    onClick={(e) => {
                        e.stopPropagation();
                        // The held tasks are the default board's (the list names no board), so its number names it.
                        sayIfNotOpened(`agentmux://task/${t().num}`, openKanbanTask({ number: t().num }));
                    }}
                >
                    <span class="kanban-held-chip__text">
                        #{t().num} {t().title}
                    </span>
                </Button>
            )}
        </Show>
    );
}
