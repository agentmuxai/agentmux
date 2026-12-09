// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Layer 1 of the universal install dialog
 * (SPEC_UNIVERSAL_INSTALL_DIALOG_2026_09_23.md §4.1): one row per step with
 * a status icon, a plain-language label, an optional right-aligned hint, and
 * one muted subline for the active or failed step.
 *
 * Icons are text glyphs with an accessible status name, so colour is never
 * the only signal.
 */

import { t } from "@/app/i18n/i18n";
import { For, Show, type JSX } from "solid-js";

import type { InstallStep, InstallStepStatus } from "./install-types";
import "./install-steps.scss";

const ICON: Record<InstallStepStatus, string> = {
    pending: "○",
    active: "◐",
    done: "✓",
    failed: "✗",
    skipped: "–",
};

const statusName = (status: InstallStepStatus): string => {
    switch (status) {
        case "pending":
            return t("installSteps.status.pending");
        case "active":
            return t("installSteps.status.active");
        case "done":
            return t("installSteps.status.done");
        case "failed":
            return t("installSteps.status.failed");
        case "skipped":
            return t("installSteps.status.skipped");
    }
};

export const InstallSteps = (props: { steps: InstallStep[] }): JSX.Element => (
    <ol class="install-steps" aria-label={t("installSteps.aria")}>
        <For each={props.steps}>
            {(step) => (
                <li
                    class="install-step"
                    data-status={step.status}
                    aria-current={step.status === "active" ? "step" : undefined}
                >
                    <span class="install-step-icon" role="img" aria-label={statusName(step.status)}>
                        {ICON[step.status]}
                    </span>
                    <span class="install-step-label">{step.label}</span>
                    <Show when={step.hint}>
                        <span class="install-step-hint">{step.hint}</span>
                    </Show>
                    <Show when={step.subline}>
                        <span class="install-step-subline">{step.subline}</span>
                    </Show>
                </li>
            )}
        </For>
    </ol>
);
