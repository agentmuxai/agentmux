// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Background-task rows in the Swarm: the agent-level "Background" bucket, and
 * the list nested under a subagent row for the tasks that subagent launched.
 * Data and grouping come from swarm-background.ts; this file only renders.
 * SPEC_BACKGROUND_TASK_STRUCTURED_FEED_AND_SWARM_OWNERSHIP_2026_09_27.md §4.
 */

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { RpcApi, type BackgroundTaskView } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AgentLeftRunning } from "@/types/rpc/AgentLeftRunning";
import { showCopyContextMenu } from "@/app/store/contextmenu";
import { useTick } from "@/app/hook/useTick";
import { formatElapsedClock } from "@/util/format-time";
import { canStopLeftovers, isBackgroundTaskVisible } from "./swarm-background";
import type { AgentBackgroundTasks } from "./swarm-background";
import "./swarm-background-tasks.scss";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";

const statusText = (status: BackgroundTaskView["status"]): string => {
    switch (status) {
        case "running":
            return t("swarm.background.running");
        case "done":
            return t("swarm.background.done");
        case "error":
            return t("swarm.background.failed");
        case "stopped":
            return t("swarm.background.stopped");
    }
};

/** Pure: the tasks still shown at `now`, in the order given. */
export function visibleBackgroundTasks(tasks: readonly BackgroundTaskView[], now: number): BackgroundTaskView[] {
    return tasks.filter((t) => isBackgroundTaskVisible(t, now));
}

/** The agent's own background tasks (and any whose subagent has no row), and what else it left running. A stopped
 *  agent has one Stop for all of it. */
export function BackgroundTaskBucket(props: {
    blockId: string | null;
    tasks: BackgroundTaskView[];
    /** All of the agent's tasks, those listed under a subagent too: its Stop ends them as well. */
    all: AgentBackgroundTasks;
    left?: AgentLeftRunning;
    /** How many `Shell()` sessions of the agent run: they have a list of their own, and end with the rest. */
    shells?: number;
}): JSX.Element {
    const count = () => props.tasks.length + (props.left?.programs.length ?? 0) + (props.left?.container ? 1 : 0);
    const stoppable = () => canStopLeftovers(props.left, props.all, props.shells ?? 0);
    return (
        <Show when={count() > 0 || stoppable()}>
            <div class="swarm-bucket swarm-bucket--background">
                <div class="swarm-bucket-header">
                    <span class="swarm-bucket-label">{t("swarm.background.label")}</span>
                    <Show when={count() > 0}>
                        <span class="swarm-bucket-count">{count()}</span>
                    </Show>
                    <Show when={stoppable() ? props.blockId : null}>{(blockId) => <StopLeftovers blockId={blockId()} />}</Show>
                </div>
                <For each={props.tasks}>{(task) => <BackgroundTaskRow task={task} />}</For>
                <Show when={props.left?.programs.length}>
                    <div class="swarm-background-row swarm-background-row--other" {...tip(props.left?.programs.join("\n"))}>
                        <span class="swarm-background-sigil">$</span>
                        <span class="swarm-background-title">{t("swarm.background.others", { count: props.left?.programs.length ?? 0 })}</span>
                    </div>
                </Show>
                <Show when={props.left?.container}>
                    <div class="swarm-background-row swarm-background-row--other">
                        <span class="swarm-background-sigil">$</span>
                        <span class="swarm-background-title">{t("swarm.background.container")}</span>
                    </div>
                </Show>
            </div>
        </Show>
    );
}

/** Ends everything a stopped agent left running. */
function StopLeftovers(props: { blockId: string }): JSX.Element {
    const [error, setError] = createSignal("");
    const stop = async () => {
        setError("");
        try {
            await RpcApi.AgentStopApiCommand(TabRpcClient, { block_id: props.blockId, stop_background: true }, { timeout: 60_000 });
        } catch (e) {
            setError(t("swarm.background.stopFailed", { error: e instanceof Error ? e.message : String(e) }));
        }
    };
    return (
        <>
            <Button density="compact" class="swarm-background-stop" onClick={stop} {...tip(t("swarm.background.stopTip"))}>
                {t("swarm.background.stop")}
            </Button>
            <Show when={error()}>
                <span class="swarm-background-stop-error" role="alert">
                    {error()}
                </span>
            </Show>
        </>
    );
}

/** The background tasks one subagent launched, under its row. */
export function SubagentBackgroundTasks(props: { tasks: BackgroundTaskView[] }): JSX.Element {
    return (
        <Show when={props.tasks.length > 0}>
            <div class="swarm-subagent-background">
                <For each={props.tasks}>{(task) => <BackgroundTaskRow task={task} nested />}</For>
            </div>
        </Show>
    );
}

function BackgroundTaskRow(props: { task: BackgroundTaskView; nested?: boolean }): JSX.Element {
    const tick = useTick(1000);
    // A finished task shows how long it ran, frozen; a running one keeps counting.
    const elapsed = createMemo(() => {
        const t = props.task;
        if (t.status !== "running") {
            return formatElapsedClock(Math.max(0, (t.ended_at_ms ?? t.last_seen_ms) - t.started_at_ms));
        }
        tick();
        return formatElapsedClock(Math.max(0, Date.now() - t.started_at_ms));
    });
    return (
        <div
            classList={{
                "swarm-background-row": true,
                "swarm-background-row--nested": !!props.nested,
                [`swarm-background-row--${props.task.status}`]: true,
            }}
            {...tip(props.task.label)}
            onContextMenu={(e) => showCopyContextMenu([{ label: t("swarm.background.copy"), value: props.task.label }], e)}
        >
            <span class="swarm-background-sigil">$</span>
            <span class="swarm-background-title">{props.task.label}</span>
            <span class="swarm-background-status">{statusText(props.task.status)}</span>
            <span class="swarm-background-elapsed">{elapsed()}</span>
        </div>
    );
}
