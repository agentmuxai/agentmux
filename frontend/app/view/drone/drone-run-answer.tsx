// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The answer to a run that waits because AgentMux stopped while one of its steps was running: run that step again, skip
// it with what it is taken to have said, or cancel the run. A panel in the run's own row; srv takes the answer only from
// the person's window (`resolvedronerun`).

import { createSignal, Match, Show, Switch, type JSX } from "solid-js";

import { Button, Field, TextArea } from "@/app/element/ui";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

type Asked = "" | "run_again" | "skip" | "cancel";

export function DroneRunAnswer(props: { runId: string; onAnswered: () => void }): JSX.Element {
    const [asked, setAsked] = createSignal<Asked>("");
    const [said, setSaid] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal("");
    const answer = async (action: Exclude<Asked, "">, output?: string) => {
        setBusy(true);
        setError("");
        try {
            await RpcApi.ResolveDroneRunCommand(TabRpcClient, { run_id: props.runId, action, ...(output !== undefined ? { output } : {}) });
            setAsked("");
            props.onAnswered();
        } catch (e) {
            setAsked("");
            setError(t("drone.answer.refused", { reason: e instanceof Error ? e.message : String(e) }));
        } finally {
            setBusy(false);
        }
    };
    return (
        <div class="drone-run-answer" role="group" aria-label={t("drone.answer.label")}>
            <Switch
                fallback={
                    <div class="drone-run-answer-choices">
                        <Button density="compact" onClick={() => setAsked("run_again")}>
                            {t("drone.answer.runAgain")}
                        </Button>
                        <Button density="compact" onClick={() => setAsked("skip")}>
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
                    <Field label={t("drone.answer.said")} description={t("drone.answer.saidHelp")} layout="stacked">
                        <TextArea rows={2} value={said()} onInput={(e) => setSaid(e.currentTarget.value)} />
                    </Field>
                    <div class="drone-run-answer-choices">
                        <Button density="compact" onClick={() => setAsked("")} disabled={busy()}>
                            {t("drone.answer.keepWaiting")}
                        </Button>
                        <Button density="compact" busy={busy()} onClick={() => void answer("skip", said())}>
                            {t("drone.answer.skipConfirm")}
                        </Button>
                    </div>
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
