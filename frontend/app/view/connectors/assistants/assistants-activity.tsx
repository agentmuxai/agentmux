// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Activity on one assistant's row (docs/specs/SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, 2A step 6 and D8). The
// last calls that connection made, newest first, with no content. A Tasks call that names a task opens it on the Kanban.
// The row counts them per tool when it is shown. The full list is read when the person opens Activity.
// reactive-coverage: one-shot the calls are read when the row is shown and again when Activity opens; nothing announces a new call

import { createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";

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
        void openKanbanTask(task, { floating: takeFloatRequest() });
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
export function AssistantActivity(props: { id: string; board: string }): JSX.Element {
    const [filter, setFilter] = createSignal("");
    const [calls, setCalls] = createSignal<AssistantCall[] | null>(null);
    const [error, setError] = createSignal("");
    const shown = () => (calls() ?? []).filter((c) => matchesEveryWord(filter(), c.tool, c.action, c.object));
    onMount(() => {
        let gone = false;
        onCleanup(() => {
            gone = true;
        });
        void RpcApi.AssistantActivityCommand(TabRpcClient, { id: props.id })
            .then((got) => {
                if (!gone) setCalls(got.calls);
            })
            .catch((e: unknown) => {
                if (!gone) setError(plainError(e));
            });
    });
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

/** Reads and changes per tool, with no object and no content. A refused call is left out, and a failed read shows nothing here. */
export function AssistantTally(props: { id: string }): JSX.Element {
    const [lines, setLines] = createSignal<ToolTally[]>([]);
    const [capped, setCapped] = createSignal(false);
    onMount(() => {
        let gone = false;
        onCleanup(() => {
            gone = true;
        });
        // reactive-coverage: one-shot the tally is read when the row is shown and again the next time the row is shown; nothing announces a new call
        void RpcApi.AssistantActivityCommand(TabRpcClient, { id: props.id })
            .then((got) => {
                if (gone) return;
                setCapped(got.calls.length >= ACTIVITY_WINDOW);
                setLines(callTallies(got.calls));
            })
            .catch(() => {
                if (!gone) setLines([]);
            });
    });
    return (
        <For each={lines()}>
            {(line) => (
                <p class="assistants-note">
                    {t(capped() ? "connectors.assistants.tally.capped" : "connectors.assistants.tally", {
                        tool: line.tool,
                        reads: String(line.reads),
                        changes: String(line.changes),
                        n: String(ACTIVITY_WINDOW),
                        when: clockOf(Math.floor(line.at / 1000)),
                    })}
                </p>
            )}
        </For>
    );
}
