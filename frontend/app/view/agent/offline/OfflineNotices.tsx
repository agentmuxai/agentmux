// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Button, CloseButton } from "@/app/element/ui";
import { For, Show, type JSX } from "solid-js";
import type { OfflineNotice } from "./offline-input";
import { t } from "@/app/i18n/i18n";

/**
 * What the pane did with the messages it held while the model API was unreachable: the ones it sent,
 * the failed turn it retried, or the offer to. These are outcomes of a recovery, not the "can't run"
 * state itself, so they stay on screen after the unavailable panel has gone, with the same wording as
 * before (they used to live in `HeldInputPanel`, which the panel replaced).
 * docs/specs/SPEC_OFFLINE_RESILIENCE_2026_10_20.md §4.3, §4.4.
 */
export function OfflineNotices(props: {
    notices: OfflineNotice[];
    onDismissNotice: (id: number) => void;
}): JSX.Element {
    return (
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
    );
}
