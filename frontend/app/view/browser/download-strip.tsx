// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The strip under the address bar that shows a pane's downloads: name,
// progress, Cancel while one runs, Show in folder when it is done
// (docs/specs/SPEC_BROWSER_PANE_DOWNLOADS_2026_10_14.md §5). It is pane
// chrome, outside the page's area, and driven only by the host's events, so a
// page can't imitate it. Text rows, no icons.

import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createEffect, For, Show, type JSX } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import type { BrowserViewModel } from "./browser-model";
import { progressText, type DownloadRow } from "./downloads";

function RowStatus(props: { row: DownloadRow }): JSX.Element {
    const row = () => props.row;
    return (
        <>
            <Show when={row().state === "running"}>
                <span class="browser-download-progress">{progressText(row())}</span>
            </Show>
            <Show when={row().state === "done"}>
                <span class="browser-download-progress">{row().reason ?? t("downloadStrip.saved")}</span>
            </Show>
            <Show when={row().state === "cancelled"}>
                <span class="browser-download-progress">{t("downloadStrip.cancelled")}</span>
            </Show>
            <Show when={row().state === "interrupted"}>
                <span class="browser-download-progress">{t("downloadStrip.interrupted")}</span>
            </Show>
            <Show when={row().state === "failed"}>
                <span class="browser-download-failed" {...tip(row().reason ?? t("downloadStrip.failed"))}>
                    {row().reason ?? t("downloadStrip.failed")}
                </span>
            </Show>
        </>
    );
}

export function DownloadStrip(props: { model: BrowserViewModel }): JSX.Element {
    const model = props.model;
    // One store row per key: a progress update changes its fields without rebuilding its row or buttons.
    const [rows, setRows] = createStore<DownloadRow[]>(model.downloadsAtom());
    createEffect(() => setRows(reconcile(model.downloadsAtom(), { key: "key" })));
    return (
        <Show when={rows.length > 0}>
            <div class="browser-downloads" role="status" aria-label={t("downloadStrip.label")}>
                <For each={rows}>
                    {(row) => (
                        <div class="browser-download-row" classList={{ "browser-download-row--failed": row.state === "failed" }}>
                            <Show
                                when={row.state !== "ignored"}
                                fallback={<span class="browser-download-failed" {...tip(row.reason)}>{row.reason}</span>}
                            >
                                <span class="browser-download-name" {...tip(row.name)}>{row.name}</span>
                                <RowStatus row={row} />
                                <span class="browser-download-actions">
                                    <Show when={row.state === "running" && row.id != null}>
                                        <Button
                                            density="compact"
                                            class="browser-download-cancel"
                                            title={t("downloadStrip.stop")}
                                            onClick={() => model.cancelDownload(row.id as number)}
                                        >
                                            {t("downloadStrip.cancel")}
                                        </Button>
                                    </Show>
                                    <Show when={row.state === "done" && row.path}>
                                        <Button
                                            density="compact"
                                            class="browser-download-reveal"
                                            title={t("downloadStrip.revealTip")}
                                            onClick={() => model.revealDownload(row.path as string)}
                                        >
                                            {t("downloadStrip.reveal")}
                                        </Button>
                                    </Show>
                                </span>
                            </Show>
                            <Show when={row.state !== "running"}>
                                <Button
                                    density="compact"
                                    class="browser-download-dismiss"
                                    title={t("downloadStrip.hideTip")}
                                    aria-label={t("downloadStrip.hideLabel")}
                                    onClick={() => model.dismissDownload(row.key)}
                                >
                                    {t("downloadStrip.hide")}
                                </Button>
                            </Show>
                        </div>
                    )}
                </For>
            </div>
        </Show>
    );
}
