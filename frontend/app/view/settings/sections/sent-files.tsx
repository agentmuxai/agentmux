// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings › Advanced › Conversation history: how much the files sent to agents take, and their clean-up. Measuring reads
// every conversation, so it waits for a click; so does a removal, on a panel in place that names the number and the size.

import { createSignal, Show, type JSX } from "solid-js";

import { Button, ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { SentFilesCleanUpResult } from "@/types/rpc/SentFilesCleanUpResult";
import type { SentFilesPart } from "@/types/rpc/SentFilesPart";
import type { SentFilesUsage } from "@/types/rpc/SentFilesUsage";
import { formatBytes } from "@/util/format-bytes";
import { SettingRow } from "../settings-controls";
import { ADVANCED_SETTINGS } from "./advanced-settings-index";

/** A long history takes minutes to read. */
const TIMEOUT = { timeout: 10 * 60 * 1000 };

const sum = (a: SentFilesPart, b: SentFilesPart): SentFilesPart => ({ files: a.files + b.files, bytes: a.bytes + b.bytes });
const shown = (p: SentFilesPart) => ({ size: formatBytes(p.bytes), files: p.files });

function problemText(problem: string | undefined): string | undefined {
    if (!problem) return undefined;
    return problem === "move_running" ? t("sentFiles.problem.moveRunning") : t("sentFiles.problem.historyUnreadable");
}

/** The numbers: the total, and its split. The second copies belong to conversations that are still there. */
function Numbers(props: { usage: SentFilesUsage }): JSX.Element {
    const { usage } = props;
    const still = (): SentFilesPart => ({ files: usage.kept.files, bytes: usage.kept.bytes + usage.copies.bytes });
    return (
        <>
            <p>{t("sentFiles.total", { size: formatBytes(still().bytes + usage.gone.bytes) })}</p>
            <ul>
                <li>{t("sentFiles.kept", shown(still()))}</li>
                <li>{t("sentFiles.gone", shown(usage.gone))}</li>
                <li>{t("sentFiles.copies", shown(usage.copies))}</li>
            </ul>
            <p>{t("sentFiles.alwaysStay")}</p>
            <Show when={problemText(usage.problem)}>{(text) => <p role="note">{text()}</p>}</Show>
        </>
    );
}

export function SentFiles(): JSX.Element {
    const [usage, setUsage] = createSignal<SentFilesUsage | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [asking, setAsking] = createSignal(false);
    const [done, setDone] = createSignal<SentFilesCleanUpResult | null>(null);
    const [error, setError] = createSignal<string | null>(null);

    const run = async (call: () => Promise<void>): Promise<void> => {
        setBusy(true);
        setError(null);
        setDone(null);
        try {
            await call();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        } finally {
            setBusy(false);
            setAsking(false);
        }
    };
    const measure = () => run(async () => void setUsage(await RpcApi.AttachmentsSentFilesCommand(TabRpcClient, TIMEOUT)));
    const cleanUp = (u: SentFilesUsage) =>
        run(async () => {
            const result = await RpcApi.AttachmentsCleanUpSentFilesCommand(TabRpcClient, { measured_at_ms: u.measured_at_ms }, TIMEOUT);
            setAsking(false);
            setUsage(result.usage);
            setDone(result);
        });

    return (
        <>
            <SettingRow
                id={ADVANCED_SETTINGS.sentFiles.id}
                label={ADVANCED_SETTINGS.sentFiles.label}
                description={ADVANCED_SETTINGS.sentFiles.description}
                control={
                    <Button busy={busy() && !asking()} disabled={busy() || asking()} onClick={() => void measure()}>
                        {busy() && !asking() ? t("historyUsage.measuring") : usage() ? t("historyUsage.measureAgain") : t("sentFiles.measure")}
                    </Button>
                }
            />
            <Show when={usage()} keyed>
                {(u) => {
                    const goes = sum(u.gone, u.copies);
                    return (
                        <div class="setting-row setting-row--indent sent-files" data-testid="sent-files" data-operator-only="">
                            <Numbers usage={u} />
                            <Show when={goes.files > 0} fallback={<p>{t("sentFiles.nothing")}</p>}>
                                <Show
                                    when={asking()}
                                    fallback={
                                        <Button icon="broom" disabled={busy()} onClick={() => setAsking(true)}>
                                            {t("sentFiles.cleanUp")}
                                        </Button>
                                    }
                                >
                                    <ConfirmPanel
                                        title={t("sentFiles.confirm.title", shown(goes))}
                                        confirmLabel={t("sentFiles.confirm.yes")}
                                        cancelLabel={t("sentFiles.confirm.no")}
                                        destructive
                                        onConfirm={() => cleanUp(u)}
                                        onCancel={() => setAsking(false)}
                                    >
                                        <p>{t("sentFiles.confirm.about")}</p>
                                    </ConfirmPanel>
                                </Show>
                            </Show>
                        </div>
                    );
                }}
            </Show>
            <Show when={done()}>
                {(r) => (
                    <p class="setting-row setting-row--indent" role="status">
                        {t("sentFiles.removed", shown(r().removed))}
                        <Show when={r().left > 0}> {t("sentFiles.left", { files: r().left })}</Show>
                    </p>
                )}
            </Show>
            <Show when={error()}>
                {(message) => (
                    <div class="settings-config-error" role="alert">
                        {message()}
                    </div>
                )}
            </Show>
        </>
    );
}
