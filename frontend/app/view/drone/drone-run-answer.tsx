// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the person does with a run that asks about the step AgentMux stopped in: run it again, skip it or cancel the
// run. srv takes `resolvedronerun` from the person's own window only.

import { createSignal, Show, type JSX } from "solid-js";

import { Button, Field, TextArea } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { DroneRunsModel, RunAnswer } from "./drone-runs-model";

/** An object or a list is handed over as one, so later steps can read its fields; anything else as the words typed. */
export function skipOutput(text: string): unknown {
    try {
        const parsed: unknown = JSON.parse(text);
        if (parsed && typeof parsed === "object") return parsed;
    } catch {
        // Not JSON: the words as typed.
    }
    return text;
}

export function DroneRunAnswer(props: { runs: DroneRunsModel; runId: string }): JSX.Element {
    const [skipping, setSkipping] = createSignal(false);
    const [output, setOutput] = createSignal("");
    const [refused, setRefused] = createSignal("");
    const busy = () => props.runs.busyKey() === `answer:${props.runId}`;
    const answer = async (action: RunAnswer) => {
        setRefused("");
        setRefused(await props.runs.answer(props.runId, action, action === "skip" ? skipOutput(output()) : undefined));
    };
    return (
        // The answer is recorded as the person's: agents can't read or press these, and they hold no keyboard command back.
        <div class="drone-runs-answer" data-operator-only="" data-operator-item="">
            <Show
                when={skipping()}
                fallback={
                    <div class="drone-runs-answer-actions">
                        <Button density="compact" disabled={busy()} onClick={() => answer("run_again")}>
                            {t("drone.runs.answerRunAgain")}
                        </Button>
                        <Button density="compact" disabled={busy()} onClick={() => setSkipping(true)}>
                            {t("drone.runs.answerSkip")}
                        </Button>
                        <Button density="compact" tone="quiet" disabled={busy()} onClick={() => answer("cancel")}>
                            {t("drone.runs.answerCancel")}
                        </Button>
                    </div>
                }
            >
                <Field label={t("drone.runs.answerOutput")}>
                    <TextArea value={output()} onInput={(e) => setOutput(e.currentTarget.value)} />
                </Field>
                <div class="drone-runs-answer-actions">
                    <Button density="compact" disabled={busy()} onClick={() => answer("skip")}>
                        {t("drone.runs.answerSkipGo")}
                    </Button>
                    <Button density="compact" tone="quiet" disabled={busy()} onClick={() => setSkipping(false)}>
                        {t("drone.runs.answerBack")}
                    </Button>
                </div>
            </Show>
            <Show when={refused()}>
                <p class="drone-runs-note drone-runs-note-error" role="alert">
                    {refused()}
                </p>
            </Show>
        </div>
    );
}
