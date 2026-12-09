// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Button, CloseButton } from "@/app/element/ui";
import { For, Show, type JSX } from "solid-js";
import type { HeldInput, OfflineNotice } from "./offline-input";
import { t } from "@/app/i18n/i18n";

/**
 * Messages typed while the model API was unreachable, with Send now and
 * Cancel, and what the pane did once it was back (the held messages it
 * sent, the failed turn it retried or offers to).
 * docs/specs/SPEC_OFFLINE_RESILIENCE_2026_10_20.md §4.3, §4.4.
 */
export function HeldInputPanel(props: {
    held: HeldInput[];
    notices: OfflineNotice[];
    onSendNow: () => void;
    onCancel: (id: string) => void;
    onDismissNotice: (id: number) => void;
    clockTime: (ms: number) => string;
}): JSX.Element {
    return (
        <>
            <Show when={props.held.length > 0}>
                <div class="agent-pending-zone agent-held-zone" role="status">
                    <div class="agent-pending-header">
                        <span class="agent-pending-header-text">{t("heldInput.held")}</span>
                        <Button density="compact" icon="paper-plane" onClick={() => props.onSendNow()}>
                            {t("heldInput.sendNow")}
                        </Button>
                    </div>
                    <For each={props.held}>
                        {(msg) => (
                            <div class="agent-pending-item agent-held-item" data-held-id={msg.id}>
                                <pre>{msg.text}</pre>
                                <span class="agent-held-time">
                                    {props.clockTime(msg.heldAt)}
                                    {msg.unconfirmed ? ` ${t("heldInput.mayHaveGone")}` : ""}
                                </span>
                                <Button density="compact" tone="quiet" onClick={() => props.onCancel(msg.id)}>
                                    {t("heldInput.cancel")}
                                </Button>
                            </div>
                        )}
                    </For>
                </div>
            </Show>
            <For each={props.notices}>
                {(n) => (
                    <div class="agent-offline-notice" role="status">
                        <span class="agent-offline-notice-text">{n.text}</span>
                        <Show when={n.retry}>
                            {(retry) => (
                                <Button density="compact" icon="rotate-right" disabled={n.retryDisabled} onClick={() => retry()()}>
                                    {t("heldInput.retry")}
                                </Button>
                            )}
                        </Show>
                        <CloseButton size="sm" label={t("heldInput.dismiss")} onClick={() => props.onDismissNotice(n.id)} />
                    </div>
                )}
            </For>
        </>
    );
}
