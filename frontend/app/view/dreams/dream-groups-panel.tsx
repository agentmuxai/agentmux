// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Groups part of Memory → Dreams: the dream groups in the order that ranks them, the agents each picks and dreams
// for now, and each runner with its privacy level (SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL §3.6). Read only:
// srv takes `agent:memory:dream_groups` from the AgentMux window only, and it changes nothing.
// reactive-coverage: one-shot the groups are read when the part opens and again from its Refresh button; the roster they are
// previewed against is srv's, so a change there shows on the next read

import { createSignal, For, onMount, Show, type JSX } from "solid-js";
import { Button, Notice, Pill } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { errorText } from "./dreams-model";
import {
    agentsShown,
    groupLabel,
    groupsAnswerOf,
    levelKey,
    levelTone,
    runnerLabel,
    type DreamGroupRow,
    type DreamGroupsAnswer,
    type GroupRunner,
} from "./dream-groups-model";

function RunnerList(props: { title: string; runners: GroupRunner[] }): JSX.Element {
    return (
        <Show when={props.runners.length > 0}>
            <div class="dream-group-runners">
                <span class="dream-group-runners-title">{props.title}</span>
                <ol>
                    <For each={props.runners}>
                        {(r) => (
                            <li>
                                <span class="dream-group-runner">{runnerLabel(r)}</span>
                                <Pill tone={levelTone(r.level)}>{t(levelKey(r.level))}</Pill>
                            </li>
                        )}
                    </For>
                </ol>
            </div>
        </Show>
    );
}

function GroupCard(props: { group: DreamGroupRow; groups: DreamGroupRow[] }): JSX.Element {
    const here = () => props.group.dreamsHere.length;
    const overlaps = () => props.group.dreamsHere.filter((d) => d.also.length > 0);
    const agents = () => agentsShown(props.group, props.groups);
    return (
        <article class="dream-group" data-group-id={props.group.id}>
            <header class="dream-group-head">
                <span class="dream-group-name">{groupLabel(props.group)}</span>
                <Pill tone="neutral">{t("memory.dreams.groups.picks", { count: props.group.picked })}</Pill>
                <Pill tone="accent">{t("memory.dreams.groups.dreamsHere", { count: here() })}</Pill>
            </header>
            <p class="dream-group-agents">
                <For each={agents().shown}>
                    {(a, i) => (
                        <span class="dream-group-agent" classList={{ "is-away": !a.here }}>
                            {i() > 0 ? ", " : ""}
                            {a.name || a.id}
                            <Show when={!a.here}>
                                {" "}
                                ({a.elsewhere ? t("memory.dreams.groups.inGroup", { group: a.elsewhere }) : t("memory.dreams.groups.neverDreams")})
                            </Show>
                        </span>
                    )}
                </For>
                <Show when={agents().more > 0}> {t("memory.dreams.groups.more", { count: agents().more })}</Show>
            </p>
            <Show when={overlaps().length > 0}>
                <p class="dream-group-note">
                    {t("memory.dreams.groups.overlap", { agents: overlaps().map((d) => d.id).join(", ") })}
                </p>
            </Show>
            <Show
                when={props.group.proposers.length > 0}
                fallback={<p class="dream-group-note">{t("memory.dreams.groups.noRunners")}</p>}
            >
                <RunnerList title={t("memory.dreams.groups.proposers")} runners={props.group.proposers} />
            </Show>
            <RunnerList title={t("memory.dreams.groups.checkers")} runners={props.group.checkers} />
        </article>
    );
}

export function DreamGroupsPanel(): JSX.Element {
    const [answer, setAnswer] = createSignal<DreamGroupsAnswer | null>(null);
    const [loading, setLoading] = createSignal(true);
    const [error, setError] = createSignal<string | null>(null);
    const load = () => {
        setLoading(true);
        setError(null);
        RpcApi.DreamGroupsCommand(TabRpcClient, {})
            .then(
                (r) => setAnswer(groupsAnswerOf(r.answer)),
                (e) => setError(t("memory.dreams.groups.loadFailed", { error: errorText(e) }))
            )
            .finally(() => setLoading(false));
    };
    onMount(load);
    return (
        <div class="dream-groups">
            <p class="dreams-control-note">{t("memory.dreams.groups.explainer")}</p>
            <Show when={error()}>
                <Notice tone="danger">{error()}</Notice>
            </Show>
            <Show when={answer()?.error}>
                <Notice tone="danger">{t("memory.dreams.groups.unreadable", { error: answer()?.error ?? "" })}</Notice>
            </Show>
            <Show when={answer()}>
                {(a) => (
                    <>
                        <Show when={a().groups.length === 0 && !a().error}>
                            <p class="dreams-control-note">{t("memory.dreams.groups.none")}</p>
                        </Show>
                        <For each={a().groups}>{(g) => <GroupCard group={g} groups={a().groups} />}</For>
                        <Show when={a().never.length > 0}>
                            <p class="dream-group-note">{t("memory.dreams.groups.never", { ids: a().never.join(", ") })}</p>
                        </Show>
                    </>
                )}
            </Show>
            <Button density="compact" disabled={loading()} onClick={load}>
                {t("memory.dreams.groups.refresh")}
            </Button>
        </div>
    );
}

DreamGroupsPanel.displayName = "DreamGroupsPanel";
