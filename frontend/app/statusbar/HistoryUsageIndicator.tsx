// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * HistoryUsageIndicator: the conversation history on this machine (the shared conversation-history store; the CLI's
 * own session files, archives and the audit trail are not in it), in the status bar just left of the token count.
 * Clicking opens the HistoryUsagePopover with the total and what it is made of.
 */

import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { HistoryUsage } from "@/types/rpc/HistoryUsage";
import { formatBytes } from "@/util/format-bytes";
import { HistoryUsagePopover } from "./HistoryUsagePopover";
import { Tint } from "./StatusTint";

/** How often the total is asked for again. The server measures at most every five minutes (`FRESH_FOR`), so
 *  this costs a lookup, and a change shows within about that long, not twice it. */
export const REFRESH_MS = 60 * 1000;

export const HistoryUsageIndicator = (): JSX.Element => {
    const [usage, setUsage] = createSignal<HistoryUsage | null>(null);
    const [open, setOpen] = createSignal(false);
    let ref: HTMLButtonElement | undefined;

    const load = async (refresh = false) => {
        try {
            setUsage(await RpcApi.HistoryUsageCommand(TabRpcClient, { refresh }));
        } catch (e) {
            // Keep the last total; the panel says when it was measured.
            console.warn("history usage:", e);
        }
    };

    onMount(() => {
        void load();
        const timer = setInterval(() => void load(), REFRESH_MS);
        onCleanup(() => clearInterval(timer));
    });

    return (
        <>
            <Button
                ref={ref}
                tone="quiet"
                density="compact"
                class="history-usage-indicator"
                onClick={() => setOpen(!open())}
                aria-label={t("historyUsage.indicatorAria")}
                aria-haspopup="dialog"
                aria-expanded={open()}
                data-tip={t("historyUsage.indicatorTip")}
            >
                <span class="sb" data-field="history">
                    <i class="fa-regular fa-clock-rotate-left sb-l" aria-hidden="true" />
                </span>{" "}
                <Tint field="history" text={usage() ? formatBytes(usage()!.total_bytes) : "…"} />
            </Button>
            <Show when={open()}>
                <HistoryUsagePopover
                    anchor={ref}
                    usage={usage()}
                    onRefresh={() => load(true)}
                    onClose={() => setOpen(false)}
                />
            </Show>
        </>
    );
};

HistoryUsageIndicator.displayName = "HistoryUsageIndicator";
