// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { browserPauseAll, browserPauseAllFailure, pausedLabel, setAgentBrowsingPaused, startBrowserPauseAll } from "@/app/store/browser-pause-all";
import { onMount, Show, type JSX } from "solid-js";
import { StatusChip } from "./StatusChip";
import { t } from "@/app/i18n/i18n";

/**
 * "Pause all agent browsing" is on: every pane an agent drives refuses its
 * calls until you resume. It names who paused (you, or the agent that did),
 * so nobody takes it for a fault, and one click on it resumes.
 */
const BrowserPauseAllStatus = (): JSX.Element => {
    onMount(startBrowserPauseAll);
    // A refused resume leaves the pause on: the chip says why, so a click that changed nothing isn't taken for a resume.
    const tip = () => {
        const why = browserPauseAllFailure();
        return why ? t("browserPauseAll.resumeFailed", { error: why }) : t("browserPauseAll.tip", { who: pausedLabel(browserPauseAll()) });
    };
    return (
        <Show when={browserPauseAll().paused}>
            <StatusChip
                data-tip={tip()}
                aria-label={tip()}
                onClick={() => setAgentBrowsingPaused(false).catch(() => {})}
            >
                <i class="fa-solid fa-pause status-icon" style={{ color: "var(--warning-text-color)" }} />
                <span style={{ color: "var(--warning-text-color)" }}>{t("browserPauseAll.label", { who: pausedLabel(browserPauseAll()) })}</span>
            </StatusChip>
        </Show>
    );
};

BrowserPauseAllStatus.displayName = "BrowserPauseAllStatus";

export { BrowserPauseAllStatus };
