// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Activity on one assistant's row (docs/specs/SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, 2A step 6 and D8). The
// last calls that connection made, newest first, with no content. A Tasks call that names a task opens it on the Kanban.
// The row counts them per tool when it is shown, and again when the section is shown again or Refresh is pressed; that
// one read is shared with the Activity panel while it is fresh (30 s), and an open panel reloads with the row on shown
// or Refresh.
// reactive-coverage: one-shot the calls are read when the row is shown, shared with Activity, and again when the section
// is shown again or Refresh is pressed; nothing announces a new call

import { createEffect, createSignal, For, on, onCleanup, onMount, Show, type Accessor, type JSX } from "solid-js";

import { sayIfNotOpened } from "@/app/element/link-failed";
import { EmptyState, FilterInput, Notice, Pill } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { takeFloatRequest } from "@/app/store/float-modifier";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AssistantCall } from "@/types/rpc/AssistantCall";
import { matchesEveryWord } from "@/app/util/fuzzysearch";
import { openKanbanTask } from "@/app/util/open-kanban-task";
import { clockOf, plainError } from "./assistants-model";

/** A board slug the Kanban link can carry. A bare task link is the default board, which is not this assistant's. */
const BOARD_SLUG = /^[a-z0-9][a-z0-9-]{0,23}$/;

/** The address of task `num` on `board`. Copied or opened, it is that board's task, not the default board's. */
export function taskHref(board: string, num: number): string {
    return BOARD_SLUG.test(board) ? `agentmux://kanban/board/${board}/task/${num}` : `agentmux://task/${num}`;
}

/** A call that only looks. Anything else that succeeded changes something. Compared without case. */
const READ_ACTIONS = new Set(["list", "get", "read", "inbox"]);

/** The activity command returns at most this many calls, newest first. A full list can hide older ones. */
export const ACTIVITY_WINDOW = 200;

/** The read in flight (or just answered) for one connection, shared by its row's tally and its Activity panel:
 *  opening Activity shortly after the row read does not fetch the same list again. A failed read is forgotten at
 *  once, so the next ask tries again, and an entry older than `ACTIVITY_CACHE_MS` is read afresh so a panel opened
 *  later shows calls made since. The tally forgets its entry when its row leaves, so a row shown later reads afresh. */
const activityReads = new Map<string, { at: number; read: Promise<AssistantCall[]> }>();
/** How long one shared read may be reused before the next ask fetches a fresh list. */
export const ACTIVITY_CACHE_MS = 30_000;

/** The calls of one connection, read once and shared until the tally forgets them, a reload is asked for, or the read is stale. */
export function assistantActivity(id: string): Promise<AssistantCall[]> {
    const hit = activityReads.get(id);
    if (hit && Date.now() - hit.at < ACTIVITY_CACHE_MS) return hit.read;
    const read = RpcApi.AssistantActivityCommand(TabRpcClient, { id }).then((got) => got.calls);
    const entry = { at: Date.now(), read };
    activityReads.set(id, entry);
    read.catch(() => {
        if (activityReads.get(id) === entry) activityReads.delete(id);
    });
    return read;
}

/** Forget a connection's shared read, so the next ask fetches it again. */
function reloadAssistantActivity(id: string): void {
    activityReads.delete(id);
}

/** Reads and changes of one tool, and the time of its newest call that succeeded. */
export type ToolTally = { tool: string; reads: number; changes: number; at: number };

/** One line per tool that succeeded. A refused call is left out. The tool's first spelling is kept. */
export function callTallies(calls: readonly AssistantCall[]): ToolTally[] {
    const by = new Map<string, ToolTally>();
    for (const call of calls) {
        if (!call.ok) continue;
        const key = call.tool.toLowerCase();
        let row = by.get(key);
        if (row == null) {
            row = { tool: call.tool, reads: 0, changes: 0, at: call.at };
            by.set(key, row);
        } else if (call.at > row.at) {
            row.at = call.at;
        }
        if (READ_ACTIONS.has(call.action.toLowerCase())) row.reads += 1;
        else row.changes += 1;
    }
    return [...by.values()].sort((a, b) => b.at - a.at || a.tool.localeCompare(b.tool));
}

/** The task number a Tasks call named, or none. The other tools name no task. */
export function taskNum(call: Pick<AssistantCall, "tool" | "object">): number | null {
    if (call.tool.toLowerCase() !== "tasks") return null;
    if (!/^[1-9][0-9]*$/.test(call.object)) return null;
    const n = Number(call.object);
    return Number.isSafeInteger(n) ? n : null;
}

function CallLine(props: { call: AssistantCall; board: string }): JSX.Element {
    const num = () => taskNum(props.call);
    const href = () => {
        const n = num();
        return n == null ? "" : taskHref(props.board, n);
    };
    const what = () => (props.call.action === "" ? props.call.tool : `${props.call.tool} ${props.call.action}`);
    const open = (e: MouseEvent) => {
        const n = num();
        if (n == null) return;
        e.preventDefault();
        // A bare agentmux://task/N opens the default board. This task is on the assistant's own board.
        const task = props.board ? { number: n, board: props.board } : { number: n };
        sayIfNotOpened(href(), openKanbanTask(task, { floating: takeFloatRequest() }));
    };
    return (
        <li class="assistants-call" data-ok={props.call.ok ? "yes" : "no"}>
            <span class="assistants-call-time">{clockOf(Math.floor(props.call.at / 1000))}</span>
            <span class="assistants-call-what">{what()}</span>
            <Show when={num() != null}>
                <a href={href()} onClick={open}>
                    {t("connectors.assistants.activity.task", { n: String(num()) })}
                </a>
            </Show>
            <Show when={num() == null && props.call.object !== ""}>
                <span class="assistants-call-object">{props.call.object}</span>
            </Show>
            <Show when={!props.call.ok}>
                <Pill tone="error">{t("connectors.assistants.activity.failed")}</Pill>
            </Show>
        </li>
    );
}

/** The calls of one connection, with their objects. Mount it when the person opens Activity. */
export function AssistantActivity(props: {
    id: string;
    board: string;
    visible: Accessor<boolean>;
    epoch: Accessor<number>;
}): JSX.Element {
    const [filter, setFilter] = createSignal("");
    const [calls, setCalls] = createSignal<AssistantCall[] | null>(null);
    const [error, setError] = createSignal("");
    const shown = () => (calls() ?? []).filter((c) => matchesEveryWord(filter(), c.tool, c.action, c.object));
    let gone = false;
    let readNo = 0;
    onCleanup(() => {
        gone = true;
    });
    const load = () => {
        if (gone) return;
        const mine = ++readNo;
        setError("");
        void assistantActivity(props.id)
            .then((calls) => {
                if (!gone && mine === readNo) {
                    setError("");
                    setCalls(calls);
                }
            })
            .catch((e: unknown) => {
                if (!gone && mine === readNo) setError(plainError(e));
            });
    };
    onMount(load);
    // The row's tally reloads the shared read when the section is shown again or Refresh is pressed; the open panel
    // joins that fresh read (a microtask after the signal update, so the tally's effect has already evicted the old
    // cache entry) instead of keeping the list it loaded when it first opened or fetching the same list again.
    const follow = () => queueMicrotask(load);
    createEffect(
        on(
            () => props.visible(),
            (shown) => {
                if (shown) follow();
            },
            { defer: true }
        )
    );
    createEffect(
        on(
            () => props.epoch(),
            () => follow(),
            { defer: true }
        )
    );
    return (
        <div class="assistants-activity" role="region" aria-label={t("connectors.assistants.activity")}>
            <FilterInput
                value={filter()}
                onInput={setFilter}
                placeholder={t("connectors.assistants.activity.filter")}
                ariaLabel={t("connectors.assistants.activity.filter")}
                paneFocus={false}
            />
            <Show when={error()}>
                <Notice tone="warning">{error()}</Notice>
            </Show>
            <Show when={calls()} fallback={<Show when={!error()}><EmptyState loading /></Show>}>
                {(list) => (
                    <Show when={list().length > 0} fallback={<p class="assistants-note">{t("connectors.assistants.activity.empty")}</p>}>
                        <Show when={shown().length > 0} fallback={<p class="assistants-note">{t("connectors.assistants.activity.none")}</p>}>
                            <ul class="assistants-calls">
                                <For each={shown()}>{(call) => <CallLine call={call} board={props.board} />}</For>
                            </ul>
                        </Show>
                    </Show>
                )}
            </Show>
        </div>
    );
}

/**
 * Reads and changes per tool, with no object and no content. A refused call is left out, and a failed read shows
 * nothing here. Read when the row is shown, again when the section is shown again or Refresh is pressed (the model's
 * `epoch`), and shared with the Activity panel; nothing announces a new call.
 */
export function AssistantTally(props: { id: string; visible: Accessor<boolean>; epoch: Accessor<number> }): JSX.Element {
    const [lines, setLines] = createSignal<ToolTally[]>([]);
    const [capped, setCapped] = createSignal(false);
    let gone = false;
    let readNo = 0;
    onCleanup(() => {
        gone = true;
        // The row is leaving: its shared read goes with it, so a row for this connection shown later reads afresh.
        reloadAssistantActivity(props.id);
    });
    // reactive-coverage: one-shot the tally is read when the row is shown, shared with Activity, and again when the
    // section is shown again or Refresh is pressed; nothing announces a new call
    const load = (fresh: boolean) => {
        if (fresh) reloadAssistantActivity(props.id);
        const mine = ++readNo;
        void assistantActivity(props.id)
            .then((calls) => {
                if (gone || mine !== readNo) return;
                setCapped(calls.length >= ACTIVITY_WINDOW);
                setLines(callTallies(calls));
            })
            .catch(() => {
                if (!gone && mine === readNo) setLines([]);
            });
    };
    onMount(() => load(false));
    createEffect(
        on(
            () => props.visible(),
            (shown) => {
                if (shown) load(true);
            },
            { defer: true }
        )
    );
    createEffect(
        on(
            () => props.epoch(),
            () => load(true),
            { defer: true }
        )
    );
    return (
        <For each={lines()}>
            {(line) => (
                <p class="assistants-note">
                    {t(capped() ? "connectors.assistants.tally.capped" : "connectors.assistants.tally", {
                        tool: line.tool,
                        reads: t("connectors.assistants.tallyReads", { count: line.reads }),
                        changes: t("connectors.assistants.tallyChanges", { count: line.changes }),
                        n: String(ACTIVITY_WINDOW),
                        when: clockOf(Math.floor(line.at / 1000)),
                    })}
                </p>
            )}
        </For>
    );
}
