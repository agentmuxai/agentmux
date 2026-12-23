// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The History pane, Storage: how much conversation history is on this
// machine and what it is made of (`history.usage`, the status bar total's
// numbers), and what is kept for how long.

import { createEffect, createMemo, createSignal, For, on, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { formatLocale, t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { kindLabel, kindNote, kindShare, problemText, shownKinds } from "@/app/statusbar/history-usage-kinds";
import { measuredAgo } from "@/app/statusbar/HistoryUsagePopover";
import type { HistoryUsage } from "@/types/rpc/HistoryUsage";
import { formatBytes } from "@/util/format-bytes";

import "@/app/view/warden-shared/warden-manager-chrome.scss";
import "../history-sections.scss";

/** What the total is made of: one row per kind, with its share. The sizes are about: kinds compress differently. */
const KindsTable = (props: { usage: HistoryUsage }): JSX.Element => (
    <Show when={shownKinds(props.usage).length > 0}>
        <table class="warden-manager-table warden-history-stores">
            <thead>
                <tr>
                    <th>{t("historyStorage.table.madeOf")}</th>
                    <th class="warden-history-share-col" />
                    <th class="warden-history-num">{t("historyStorage.table.size")}</th>
                </tr>
            </thead>
            <tbody>
                <For each={shownKinds(props.usage)}>
                    {(k) => (
                        <tr data-kind={k.key}>
                            <td {...tip(kindNote(k.key))}>{kindLabel(k.key)}</td>
                            <td class="warden-history-share-col">
                                <span class="warden-history-share" aria-hidden="true">
                                    <span class="warden-history-share-fill" style={{ width: `${kindShare(k.bytes, props.usage.total_bytes)}%` }} />
                                </span>
                            </td>
                            <td class="warden-history-num">{formatBytes(k.bytes)}</td>
                        </tr>
                    )}
                </For>
            </tbody>
        </table>
    </Show>
);

export const HistoryStorage = (props: { visible: boolean }): JSX.Element => {
    const [usage, setUsage] = createSignal<HistoryUsage | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [loading, setLoading] = createSignal(false);

    const load = async (refresh: boolean) => {
        setLoading(true);
        try {
            setUsage(await RpcApi.HistoryUsageCommand(TabRpcClient, { refresh }));
            setError(null);
        } catch (e) {
            setError(String(e));
        } finally {
            setLoading(false);
        }
    };

    // Once each time the section is shown. A failed read leaves no total, so watching the total would ask
    // again at once, for as long as the section is on screen.
    const visible = createMemo(() => props.visible);
    createEffect(
        on(visible, (shown) => {
            if (shown && usage() === null && !loading()) void load(false);
        })
    );

    return (
        <div class="warden-history-storage">
            <Show when={error()}>
                <div class="warden-manager-error">⚠ {error()}</div>
                <Show when={!usage()}>
                    <Button tone="quiet" density="compact" busy={loading()} onClick={() => load(false)}>
                        {t("historyStorage.retry")}
                    </Button>
                </Show>
            </Show>
            <Show when={usage()} fallback={<div class="warden-section-stub">{loading() ? t("historyUsage.measuring") : ""}</div>}>
                {(u) => (
                    <>
                        <div class="warden-history-total">
                            <span class="warden-history-total-bytes">{formatBytes(u().total_bytes)}</span>
                            <span class="warden-manager-dim">{t("historyStorage.total.suffix")}</span>
                        </div>
                        <KindsTable usage={u()} />
                        <Show when={problemText(u().problem)}>
                            {(text) => (
                                <div class="warden-history-problem" role="note" data-problem={u().problem?.key}>
                                    {text()}
                                </div>
                            )}
                        </Show>
                        <div class="warden-history-bar">
                            <span class="warden-manager-dim">{t("historyUsage.measured", { ago: measuredAgo(u().computed_at_ms, Date.now(), formatLocale()) })}</span>
                            <Button tone="quiet" density="compact" busy={loading()} onClick={() => load(true)}>
                                {loading() ? t("historyUsage.measuring") : t("historyUsage.measureAgain")}
                            </Button>
                        </div>
                    </>
                )}
            </Show>
            <section class="warden-history-retention" aria-label={t("historyStorage.retention.title")}>
                <h3>{t("historyStorage.retention.title")}</h3>
                <p>{t("historyStorage.retention.intro")}</p>
                <ul>
                    <li>{t("historyStorage.retention.claude")}</li>
                    <li>{t("historyStorage.retention.archived")}</li>
                    <li>{t("historyStorage.retention.messages")}</li>
                </ul>
            </section>
        </div>
    );
};

HistoryStorage.displayName = "HistoryStorage";
