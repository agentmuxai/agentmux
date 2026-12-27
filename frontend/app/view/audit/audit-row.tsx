// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One row of the Audit: when, what kind, what happened, what it cost, and the buttons that open the agents
// it is about (their history at that moment, their live pane).

import { For, Show, type JSX } from "solid-js";

import { Tooltip } from "@/app/element/tooltip";
import { Button, Pill } from "@/app/element/ui";
import { UiIcon } from "@/app/element/ui/shared";
import { onLinkClick } from "@/app/element/link-open";
import { revealBlock } from "@/app/util/reveal-block";
import { openOrFocusHistoryTab } from "@/app/view/agent/open-history-tab";
import { startOpening } from "@/app/view/agent/history/history-opening";
import { makeHistoryAt } from "@/app/view/agent/history/history-start-at";
import { ageMs, formatAge } from "@/app/view/warden-shared/warden-shared";
import { resolveHistoryTarget } from "./audit-history-target";
import type { AuditEntry } from "@/types/rpc/AuditEntry";
import { costLabel, entryLinks, isFailure, KIND_CHIPS, type AuditLinkItem } from "./audit-shared";
import { t } from "@/app/i18n/i18n";

const kindLabel = (kind: string): string => KIND_CHIPS.find((c) => c.kind === kind)?.single ?? kind;

export const AuditRow = (props: { entry: AuditEntry; now: number; paneBlockId: string; sound?: boolean; lit?: boolean }): JSX.Element => {
    const failed = () => isFailure(props.entry);

    const open = async (item: AuditLinkItem, event: MouseEvent) => {
        if (item.kind === "task" || item.kind === "pr") return void onLinkClick(event, item.href);
        if (item.kind === "pane") return void revealBlock(item.blockId, { source: "audit" });
        const { link } = item;
        // The reader parses the transcript by the agent's provider, and a time-only link is in whichever
        // conversation that time falls in: neither is on the link.
        const newest = startOpening(props.paneBlockId);
        const target = await resolveHistoryTarget(link);
        if (!newest()) return;
        await openOrFocusHistoryTab({
            currentBlockId: props.paneBlockId,
            agentId: target.agentId,
            agentName: target.agentName,
            provider: target.provider,
            ...(target.positioned ? { at: makeHistoryAt({ at_ms: link.at_ms, at_byte: link.at_byte, zone: target.zone }) } : {}),
        });
    };

    return (
        <li class="audit-row" data-row-id={props.entry.id} data-variant={failed() ? "err" : "ok"} data-kind={props.entry.kind} data-lit={props.lit ? "true" : undefined}>
            <Tooltip divClassName="audit-row-time" content={new Date(props.entry.ts_ms).toLocaleString()}>
                {t("auditRow.ago", { age: formatAge(ageMs(props.entry.ts_ms, props.now)) })}
            </Tooltip>
            <Pill tone={failed() ? "error" : "neutral"} class="audit-row-kind">
                {kindLabel(props.entry.kind)}
            </Pill>
            <span class="audit-row-summary">
                <span class="audit-row-summary-text">
                    {props.entry.summary}
                    <Show when={props.entry.reason}>
                        <span class="audit-row-reason"> · {props.entry.reason}</span>
                    </Show>
                </span>
                <Show when={props.sound}>
                    <Tooltip divClassName="audit-row-sound" content={t("auditRow.playsSound")}>
                        <span role="img" aria-label={t("auditRow.playsSound")}>
                            <UiIcon name="volume-high" />
                        </span>
                    </Tooltip>
                </Show>
            </span>
            <Show when={props.entry.cost}>{(cost) => <span class="audit-row-cost">{costLabel(cost())}</span>}</Show>
            <span class="audit-row-links">
                <For each={entryLinks(props.entry)}>
                    {(item) => (
                        <Button tone="quiet" density="compact" onClick={(e) => open(item, e)}>
                            {item.label}
                        </Button>
                    )}
                </For>
            </span>
        </li>
    );
};

AuditRow.displayName = "AuditRow";
