// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Dream now" for all agents (Mind → Dreams → Passes). Before it starts, a panel
 * says how many agents get a pass, how many are left out and why, what it can
 * cost and how many of the connected assistant's passes are left. While the
 * passes run it says how many are done, and stops the ones still waiting.
 *
 * srv decides all of it (`agent:memory:dream_all_plan`); nothing is worked out here.
 */

import { createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";
import type { DreamAllPlan } from "@/types/rpc/DreamAllPlan";
import type { DreamBatch } from "@/types/rpc/DreamBatch";
import type { DreamLeftOut } from "@/types/rpc/DreamLeftOut";
import { Button, Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { errorText, REFRESH_MS } from "./dreams-model";

/** The value of the "All agents" choice: no agent's id has a `*`. */
export const ALL_AGENTS = "*all";

function leftOutPhrase(item: DreamLeftOut): string {
    const count = item.count;
    switch (item.reason) {
        case "unchanged":
            return t("memory.dreams.all.left.unchanged", { count });
        case "empty":
            return t("memory.dreams.all.left.empty", { count });
        case "waiting":
            return t("memory.dreams.all.left.waiting", { count });
        case "open":
            return t("memory.dreams.all.left.open", { count });
        case "never":
            return t("memory.dreams.all.left.never", { count });
    }
}

/** A sum of money as the panel shows it, rounded up to the cent. */
export const dollars = (usd: number): string => `$${(Math.ceil(usd * 100 - 1e-6) / 100).toFixed(2)}`;

/** The plan and the running batch, read at mount and again while passes are still open. */
export function createDreamAll(onQueued: () => void) {
    const [plan, setPlan] = createSignal<DreamAllPlan | null>(null);
    // A failed read goes away with the next one that works; a failed start or stop stays until the next of those.
    const [readError, setReadError] = createSignal<string | null>(null);
    const [actError, setError] = createSignal<string | null>(null);
    const error = () => actError() ?? readError();
    const [busy, setBusy] = createSignal(false);
    const read = () =>
        Promise.resolve(RpcApi.DreamAllPlanCommand(TabRpcClient, {})).then(
            (p) => {
                setPlan(p ?? null);
                setReadError(null);
            },
            (e) => setReadError(t("memory.dreams.all.planFailed", { error: errorText(e) }))
        );
    const act = (run: () => Promise<unknown>, failed: (error: string) => string) => {
        setBusy(true);
        setError(null);
        return Promise.resolve(run())
            .then(
                () => onQueued(),
                (e) => setError(failed(errorText(e)))
            )
            .then(read)
            .finally(() => setBusy(false));
    };
    const start = () =>
        act(
            () => RpcApi.DreamAllCommand(TabRpcClient, {}),
            (error) => t("memory.dreams.now.failed", { error })
        );
    const stop = () =>
        act(
            () => RpcApi.DreamAllStopCommand(TabRpcClient, {}),
            (error) => t("memory.dreams.all.stopFailed", { error })
        );
    onMount(() => void read());
    const timer = setInterval(() => {
        const batch = plan()?.batch;
        if (batch && batch.open + batch.waiting_for_limit > 0) void read();
    }, REFRESH_MS);
    onCleanup(() => clearInterval(timer));
    return { plan, error, busy, read, start, stop };
}

export type DreamAllState = ReturnType<typeof createDreamAll>;

/** Who takes the passes and what they can cost: one thought when a connected assistant takes them with no limit. */
export function runnerLines(plan: DreamAllPlan): string[] {
    // With none of the passes able to run, there is no one to name and no cost to say.
    if (plan.no_assistant >= plan.will_dream) return [];
    const cost = plan.max_cost_usd === null ? null : dollars(plan.max_cost_usd);
    if (plan.assistant_takes && plan.assistant_passes_max === null) {
        if (cost === null) return [t("memory.dreams.all.assistantNoLimit")];
        return plan.paid_proposals
            ? [t("memory.dreams.all.assistantThenPaid", { cost })]
            : [t("memory.dreams.all.assistantNoLimit"), t("memory.dreams.all.checkCost", { cost })];
    }
    const money = cost === null ? t("memory.dreams.all.noCost") : t("memory.dreams.all.cost", { cost });
    if (plan.assistant_passes_max === null) return [money];
    const left = { left: plan.assistant_passes_left ?? 0, max: plan.assistant_passes_max };
    return [t("memory.dreams.all.assistantLeft", left), money];
}

/** Passes of the last "All agents" that have neither finished nor been stopped. */
const stillOpen = (batch: DreamBatch | null): number => (batch ? batch.open + batch.waiting_for_limit : 0);

/** What "All agents" would do, shown before it starts. */
export function DreamAllPlanPanel(props: { plan: DreamAllPlan }): JSX.Element {
    const leftOut = () => props.plan.left_out.filter((l) => l.count > 0);
    return (
        <div class="dreams-all-plan" role="group" aria-label={t("memory.dreams.all.planAria")}>
            <p class="dreams-all-lead">
                {props.plan.will_dream > 0
                    ? t("memory.dreams.all.will", { count: props.plan.will_dream })
                    : t("memory.dreams.all.none")}
            </p>
            <Show when={leftOut().length > 0}>
                <p class="dreams-control-note">
                    {t("memory.dreams.all.leftOut", { list: leftOut().map(leftOutPhrase).join(", ") })}
                </p>
            </Show>
            <Show when={props.plan.will_dream > 0}>
                <Show when={props.plan.likely_reach !== null}>
                    <p class="dreams-control-note">
                        {t("memory.dreams.all.reach", { count: props.plan.likely_reach ?? 0 })}
                    </p>
                </Show>
                <Show when={props.plan.no_assistant > 0}>
                    <p class="dreams-control-note">
                        {t("memory.dreams.all.noAssistant", { count: props.plan.no_assistant })}
                    </p>
                </Show>
                <For each={runnerLines(props.plan)}>{(line) => <p class="dreams-control-note">{line}</p>}</For>
                {/* While passes wait, the progress below says it. */}
                <Show when={!props.plan.dreams_on && !stillOpen(props.plan.batch)}>
                    <p class="dreams-control-note">{t("memory.dreams.all.off")}</p>
                </Show>
            </Show>
        </div>
    );
}

/** How far the last "All agents" got, with Stop while passes still wait. */
export function DreamAllProgress(props: { batch: DreamBatch; dreamsOn: boolean; busy: boolean; onStop: () => void }): JSX.Element {
    const unfinished = () => stillOpen(props.batch);
    const done = () => props.batch.total - unfinished() - props.batch.stopped - props.batch.left_at_limit;
    const counts = () => ({ done: done(), total: props.batch.total });
    const running = () => unfinished() > 0;
    return (
        <div class="dreams-all-progress">
            <div class="dreams-control-row">
                <span aria-live="polite">
                    {running()
                        ? t("memory.dreams.all.running", counts())
                        : props.batch.stopped > 0
                          ? t("memory.dreams.all.stopped", counts())
                          : t("memory.dreams.all.finished", counts())}
                </span>
                <Show when={props.batch.queued > 0}>
                    <Button density="compact" disabled={props.busy} onClick={() => props.onStop()}>
                        {t("memory.dreams.all.stop")}
                    </Button>
                </Show>
            </div>
            <Show when={running()}>
                <div
                    class="dreams-all-bar"
                    role="progressbar"
                    aria-label={t("memory.dreams.all.barAria")}
                    aria-valuemin={0}
                    aria-valuemax={props.batch.total}
                    aria-valuenow={done()}
                >
                    <div class="dreams-all-bar-fill" style={{ width: `${(100 * done()) / Math.max(1, props.batch.total)}%` }} />
                </div>
                <Show when={!props.dreamsOn}>
                    <p class="dreams-control-note">{t("memory.dreams.all.off")}</p>
                </Show>
                <Show when={props.batch.waiting_for_assistant > 0}>
                    <p class="dreams-control-note">
                        {t("memory.dreams.all.waitingAssistant", { count: props.batch.waiting_for_assistant })}
                    </p>
                </Show>
                <Show when={props.batch.waiting_for_limit > 0}>
                    <p class="dreams-control-note">
                        {t("memory.dreams.all.waitingLimit", { count: props.batch.waiting_for_limit })}
                    </p>
                </Show>
            </Show>
            <Show when={props.batch.queued > 0}>
                <p class="dreams-control-note">{t("memory.dreams.all.stopNote")}</p>
            </Show>
            <Show when={props.batch.ready > 0}>
                <p class="dreams-control-note">{t("memory.dreams.all.ready", { count: props.batch.ready })}</p>
            </Show>
            <Show when={props.batch.left_at_limit > 0}>
                <p class="dreams-control-note">{t("memory.dreams.all.atLimit", { count: props.batch.left_at_limit })}</p>
            </Show>
        </div>
    );
}

/** A failed read, start or stop, in place. */
export function DreamAllError(props: { state: DreamAllState }): JSX.Element {
    return (
        <Show when={props.state.error()}>
            <Notice tone="danger">{props.state.error()}</Notice>
        </Show>
    );
}
