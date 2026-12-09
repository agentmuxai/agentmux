// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Button } from "@/app/element/ui";
import { incidentMessage, incidentReport, recentIncidents, type Incident } from "@/app/init/incidents";
import { writeText } from "@/util/clipboard";
import { createSignal, For, Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";

/**
 * What AgentMux recovered from, kept after its notice is closed: the backend
 * status panel's "Recent incidents", newest first, each with when, what, why,
 * what was saved, and a report to copy
 * (docs/specs/SPEC_RECOVERY_NOTICES_AND_TOASTS_2026_10_16.md §4.3).
 */
export const RecentIncidents = (): JSX.Element => (
    <Show when={recentIncidents().length > 0}>
        <div class="status-bar-popover-section-title">{t("recentIncidents.title")}</div>
        <div class="status-bar-incidents" role="list" aria-label={t("recentIncidents.title")}>
            <For each={recentIncidents()}>{(i) => <IncidentRow incident={i} />}</For>
        </div>
        <div class="status-bar-popover-divider" />
    </Show>
);

RecentIncidents.displayName = "RecentIncidents";

const IncidentRow = (props: { incident: Incident }): JSX.Element => {
    const [copied, setCopied] = createSignal<"" | "copied" | "failed">("");
    const open = () => !props.incident.acknowledged_at_ms;
    return (
        <div class={`status-bar-incident${open() ? " status-bar-incident--open" : ""}`} role="listitem">
            <div class="status-bar-incident-head">
                <span class="status-bar-incident-what">{props.incident.what}</span>
                <span class="status-bar-incident-when">{new Date(props.incident.at_ms).toLocaleString()}</span>
            </div>
            <div class="status-bar-incident-text">{incidentMessage(props.incident)}</div>
            <Button
                density="compact"
                tone="quiet"
                class="status-bar-incident-copy"
                onClick={() => {
                    // Through the host: CEF blocks navigator.clipboard.
                    writeText(incidentReport(props.incident)).then(
                        () => setCopied("copied"),
                        () => setCopied("failed")
                    );
                }}
            >
                {copied() === "copied" ? t("recentIncidents.copied") : copied() === "failed" ? t("recentIncidents.copyFailed") : t("recentIncidents.copyReport")}
            </Button>
        </div>
    );
};
