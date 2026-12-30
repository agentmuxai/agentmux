// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The answer to a run that waits because AgentMux stopped while one of its steps was running: run that step again, skip
// it with what it is taken to have said, or cancel the run. A panel in the run's own row; srv takes the answer only from
// the person's window (`resolvedronerun`). A run with several such steps asks about them one at a time, so the panel names
// the one it asks about, and the answer carries it.

import { createEffect, createMemo, createSignal, Match, on, Show, Switch, type JSX } from "solid-js";

import { Button, Field, TextArea } from "@/app/element/ui";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

type Asked = "" | "run_again" | "skip" | "cancel";

/** The step the question is about, read from the reason the run gives (srv: `scheduler/attention.rs`); "" until known. */
function askedStep(reason: string | undefined): string {
    return /^block (.+) was running when the run stopped/.exec(reason ?? "")?.[1] ?? "";
}

/** What the skipped step is taken to have said, and the answer that skips it: the person's own, like the two confirm
 *  panels beside it. */
function SkipForm(props: { said: string; busy: boolean; onSaid: (said: string) => void; onKeep: () => void; onSkip: () => void }): JSX.Element {
    return (
        <div class="drone-run-answer-skip" data-operator-only="">
            <Field label={t("drone.answer.said")} description={t("drone.answer.saidHelp")} layout="stacked">
                <TextArea rows={2} value={props.said} onInput={(e) => props.onSaid(e.currentTarget.value)} />
            </Field>
            <div class="drone-run-answer-choices">
                <Button density="compact" onClick={props.onKeep} disabled={props.busy}>
                    {t("drone.answer.keepWaiting")}
                </Button>
                <Button density="compact" busy={props.busy} onClick={props.onSkip}>
                    {t("drone.answer.skipConfirm")}
                </Button>
            </div>
        </div>
    );
}

export function DroneRunAnswer(props: { runId: string; reason: string | undefined; onAnswered: () => void }): JSX.Element {
    const step = createMemo(() => askedStep(props.reason));
    const [asked, setAsked] = createSignal<Asked>("");
    const [said, setSaid] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal("");
    // A choice or a typed result belongs to the step it was made for.
    createEffect(
        on(
            step,
            () => {
                setAsked("");
                setSaid("");
            },
            { defer: true }
        )
    );
    const answer = async (action: Exclude<Asked, "">, output?: string) => {
        setBusy(true);
        setError("");
        try {
            await RpcApi.ResolveDroneRunCommand(TabRpcClient, { run_id: props.runId, action, block_id: step(), ...(output !== undefined ? { output } : {}) });
            setAsked("");
            props.onAnswered();
        } catch (e) {
            setAsked("");
            setError(t("drone.answer.refused", { reason: e instanceof Error ? e.message : String(e) }));
            // The question may have moved on: read the run again.
            props.onAnswered();
        } finally {
            setBusy(false);
        }
    };
    return (
        <div class="drone-run-answer" role="group" aria-label={t("drone.answer.label")}>
            <Show when={step()}>
                <p class="drone-run-answer-step">{t("drone.answer.step", { step: step() })}</p>
            </Show>
            <Switch
                fallback={
                    <div class="drone-run-answer-choices">
                        <Button density="compact" onClick={() => setAsked("run_again")} disabled={!step()}>
                            {t("drone.answer.runAgain")}
                        </Button>
                        <Button density="compact" onClick={() => setAsked("skip")} disabled={!step()}>
                            {t("drone.answer.skip")}
                        </Button>
                        <Button density="compact" onClick={() => setAsked("cancel")}>
                            {t("drone.answer.cancelRun")}
                        </Button>
                    </div>
                }
            >
                <Match when={asked() === "run_again"}>
                    <ConfirmPanel
                        operatorOnly
                        title={t("drone.answer.runAgainTitle")}
                        confirmLabel={t("drone.answer.runAgainConfirm")}
                        cancelLabel={t("drone.answer.keepWaiting")}
                        onConfirm={() => answer("run_again")}
                        onCancel={() => setAsked("")}
                    >
                        {t("drone.answer.runAgainBody")}
                    </ConfirmPanel>
                </Match>
                <Match when={asked() === "skip"}>
                    <SkipForm
                        said={said()}
                        busy={busy()}
                        onSaid={setSaid}
                        onKeep={() => setAsked("")}
                        onSkip={() => answer("skip", said())}
                    />
                </Match>
                <Match when={asked() === "cancel"}>
                    <ConfirmPanel
                        operatorOnly
                        destructive
                        title={t("drone.answer.cancelTitle")}
                        confirmLabel={t("drone.answer.cancelRun")}
                        cancelLabel={t("drone.answer.keepWaiting")}
                        onConfirm={() => answer("cancel")}
                        onCancel={() => setAsked("")}
                    >
                        {t("drone.answer.cancelBody")}
                    </ConfirmPanel>
                </Match>
            </Switch>
            <Show when={error()}>
                <p class="drone-run-answer-error" role="alert">
                    {error()}
                </p>
            </Show>
        </div>
    );
}
