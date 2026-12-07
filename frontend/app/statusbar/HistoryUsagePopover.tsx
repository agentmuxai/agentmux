// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * HistoryUsagePopover: the conversation history on this machine (the status-bar total) and what it is made of: messages,
 * jekts, thinking, tool calls, tool results. Read-only. Nothing here deletes history, because AgentMux keeps it forever.
 * "Open Storage" goes to the Audit pane's Storage section. The sibling of DiskVolumesPopover.
 */

import { createSignal, For, Show, type JSX } from "solid-js";
import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { openAuditSection } from "@/app/view/audit/open-audit";
import type { HistoryUsage } from "@/types/rpc/HistoryUsage";
import { formatLocale } from "@/app/i18n/i18n";
import { formatBytes } from "@/util/format-bytes";
import { formatRelativeTime } from "@/util/format-time";
import { tip } from "@/app/element/tip";
import { kindLabel, kindNote, kindShare, problemText, shownKinds } from "./history-usage-kinds";

interface HistoryUsagePopoverProps {
    anchor: PopoverAnchor;
    /** The last measurement, or null before the first arrives. */
    usage: HistoryUsage | null;
    onRefresh: () => Promise<void>;
    onClose: () => void;
}

/** "5 min. ago", "now": when the numbers were measured. */
export function measuredAgo(computedAtMs: number, nowMs: number, locale?: string): string {
    return formatRelativeTime(computedAtMs, nowMs, { locale, nowBelowSecs: 60 });
}

/** The kinds the total is made of, each with its share of it. The sizes are about: kinds compress differently. */
const KindList = (props: { usage: HistoryUsage }): JSX.Element => (
    <Show when={shownKinds(props.usage).length > 0}>
        <div class="history-usage-subtitle">{t("historyUsage.madeOf")}</div>
        <div class="history-usage-list">
            <For each={shownKinds(props.usage)}>
                {(k) => (
                    <div class="history-usage-row" data-kind={k.key}>
                        <span class="history-usage-label" {...tip(kindNote(k.key))}>
                            {kindLabel(k.key)}
                        </span>
                        <span class="history-usage-bar" aria-hidden="true">
                            <span class="history-usage-bar-fill" style={{ width: `${kindShare(k.bytes, props.usage.total_bytes)}%` }} />
                        </span>
                        <span class="history-usage-bytes">{formatBytes(k.bytes)}</span>
                    </div>
                )}
            </For>
        </div>
    </Show>
);

export const HistoryUsagePopover = (props: HistoryUsagePopoverProps): JSX.Element => {
    const [refreshing, setRefreshing] = createSignal(false);
    const refresh = async () => {
        setRefreshing(true);
        try {
            await props.onRefresh();
        } finally {
            setRefreshing(false);
        }
    };

    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-end"
            fitHeight
            onDismiss={props.onClose}
            class="history-usage-popover"
            role="dialog"
            aria-label={t("historyUsage.aria")}
            style={{ width: "340px" }}
        >
            <div class="history-usage-header">
                <span class="history-usage-title">{t("historyUsage.title")}</span>
                <span class="history-usage-note">{t("historyUsage.keptForever")}</span>
            </div>
            <Show when={props.usage} fallback={<div class="history-usage-empty">{t("historyUsage.measuring")}</div>}>
                {(usage) => (
                    <>
                        <div class="history-usage-total">{formatBytes(usage().total_bytes)}</div>
                        <KindList usage={usage()} />
                        <Show when={problemText(usage().problem)}>
                            {(text) => (
                                <div class="history-usage-warning" role="note" data-problem={usage().problem?.key}>
                                    {text()}
                                </div>
                            )}
                        </Show>
                        <div class="history-usage-footer">
                            <span class="history-usage-note">{t("historyUsage.measured", { ago: measuredAgo(usage().computed_at_ms, Date.now(), formatLocale()) })}</span>
                            <Button tone="quiet" density="compact" busy={refreshing()} onClick={() => refresh()}>
                                {refreshing() ? t("historyUsage.measuring") : t("historyUsage.measureAgain")}
                            </Button>
                            <Button
                                tone="quiet"
                                density="compact"
                                onClick={() => {
                                    props.onClose();
                                    void openAuditSection("storage");
                                }}
                            >
                                {t("historyUsage.openHistory")}
                            </Button>
                        </div>
                    </>
                )}
            </Show>
        </AnchoredPopover>
    );
};

HistoryUsagePopover.displayName = "HistoryUsagePopover";
