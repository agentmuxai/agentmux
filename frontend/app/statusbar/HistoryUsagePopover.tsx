// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * HistoryUsagePopover: the compacted conversation history on this machine (the status-bar total), and, in a group
 * of their own that is not in that total, the other stores of history. Read-only. Nothing here deletes history, because
 * AgentMux keeps it forever. "Open Storage" goes to the Audit pane's Storage section. The sibling of DiskVolumesPopover.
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
import { groupStores } from "./history-usage-groups";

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

/** The store that is the total, with its share, then the stores listed outside it (and the free space), under "Not in the total". */
const StoreLists = (props: { usage: HistoryUsage }): JSX.Element => {
    const groups = () => groupStores(props.usage.stores);
    const share = (bytes: number): number => (props.usage.total_bytes > 0 ? Math.min(100, (bytes / props.usage.total_bytes) * 100) : 0);
    return (
        <>
            <div class="history-usage-list">
                <For each={groups().counted}>
                    {(s) => (
                        <div class="history-usage-row" data-store={s.key}>
                            <span class="history-usage-label">{s.label}</span>
                            <span class="history-usage-bar" aria-hidden="true">
                                <span class="history-usage-bar-fill" style={{ width: `${share(s.bytes)}%` }} />
                            </span>
                            <span class="history-usage-bytes">{formatBytes(s.bytes)}</span>
                        </div>
                    )}
                </For>
            </div>
            <Show when={groups().outside.length > 0 || (props.usage.reclaimable_bytes ?? 0) > 0}>
                <div class="history-usage-subtitle" data-group="not-in-total">{t("historyUsage.notInTotal")}</div>
                <div class="history-usage-list" role="group" aria-label={t("historyUsage.notInTotal")}>
                    <For each={groups().outside}>
                        {(s) => (
                            <div class="history-usage-row history-usage-row-outside" data-store={s.key}>
                                <span class="history-usage-label">{s.label}</span>
                                <span class="history-usage-bytes">{formatBytes(s.bytes)}</span>
                            </div>
                        )}
                    </For>
                    <Show when={(props.usage.reclaimable_bytes ?? 0) > 0}>
                        <div class="history-usage-row history-usage-row-outside" data-store="reclaimable">
                            <span class="history-usage-label">{t("historyUsage.reclaimable")}</span>
                            <span class="history-usage-bytes">{formatBytes(props.usage.reclaimable_bytes)}</span>
                        </div>
                    </Show>
                </div>
            </Show>
        </>
    );
};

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
                        <StoreLists usage={usage()} />
                        <Show when={usage().compression?.waiting}>
                            {(who) => (
                                <div class="history-usage-warning" role="note" data-compression-waiting>
                                    {t("historyUsage.compressionWaiting", { who: who() })}
                                </div>
                            )}
                        </Show>
                        <Show when={usage().agents.length > 0}>
                            <div class="history-usage-subtitle">{t("historyUsage.largest")}</div>
                            <div class="history-usage-list">
                                <For each={usage().agents}>
                                    {(a) => (
                                        <div class="history-usage-row" data-agent={a.definition_id}>
                                            <span class="history-usage-label">{a.name}</span>
                                            <span class="history-usage-bytes">{formatBytes(a.bytes)}</span>
                                        </div>
                                    )}
                                </For>
                            </div>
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
