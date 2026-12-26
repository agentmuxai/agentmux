// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Button, Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { Show, type JSX } from "solid-js";
import type { TermStartProblem } from "./term-start";

/** A notice inside the terminal when its process didn't start, so the pane is never just blank. */
export function TermStartPanel(props: { problem: TermStartProblem | null; onRetry: () => unknown }): JSX.Element {
    const text = (problem: TermStartProblem) =>
        problem.kind === "failed" ? t("termView.start.failed", { error: problem.message }) : t("termView.start.slow");
    return (
        <Show when={props.problem}>
            {(problem) => (
                <Notice
                    class="term-start-panel"
                    tone={problem().kind === "failed" ? "danger" : "accent"}
                    label={problem().kind === "failed" ? t("termView.start.failedLabel") : undefined}
                    actions={
                        <Button tone="accent" onClick={() => props.onRetry()}>
                            {t("termView.start.retry")}
                        </Button>
                    }
                >
                    {text(problem())}
                </Notice>
            )}
        </Show>
    );
}
