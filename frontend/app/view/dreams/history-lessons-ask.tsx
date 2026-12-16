// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// LessonsAsk: the second question of Memory → History (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §5.6),
// asked once history dreaming is on: may Dreams turn what the history layer found into lessons for the agent's memory notes?
// It is the one place a conversation becomes a proposal for the notes, so it is its own question, off until the person says
// yes: an in-pane confirm panel (never a window), put away by "Not now" until the person asks for it again.

import { Show, type JSX } from "solid-js";
import { Button, ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import "./history-layer-manager.scss";

export function LessonsAsk(props: { failed: string | null; later: boolean; onTurnOn: () => Promise<void>; onLater: (later: boolean) => void }): JSX.Element {
    return (
        <Show
            when={!props.later}
            fallback={
                <Button density="compact" onClick={() => props.onLater(false)}>
                    {t("memory.history.lessons.reopen")}
                </Button>
            }
        >
            <ConfirmPanel
                title={t("memory.history.lessons.title")}
                confirmLabel={t("memory.history.lessons.turnOn")}
                cancelLabel={t("memory.history.lessons.later")}
                onConfirm={props.onTurnOn}
                onCancel={() => props.onLater(true)}
            >
                {t("memory.history.lessons.text")}
                <Show when={props.failed}>
                    <span class="history-failed">{t("memory.history.lessons.failed", { error: props.failed })}</span>
                </Show>
            </ConfirmPanel>
        </Show>
    );
}
