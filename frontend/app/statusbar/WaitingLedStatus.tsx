// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { attentionItems, attentionWho } from "@/app/notification/attention-list";
import { waitingApps, waitingElsewhere, waitingPanes } from "@/app/notification/waiting-for-you";
import { createEffect, createMemo, on, Show, type JSX } from "solid-js";
import { refitStatusBar } from "./status-bar-fit";
import { StatusChip } from "./StatusChip";
import { goToSummaryRow } from "./summary-go";
import { ledTip, ledWaits, nextWait, otherWindowWaits } from "./waiting-led";

/**
 * An LED of its own that blinks while any prompt waits on the person (a question, a permission, a consent, a hand-off):
 * the visual twin of the three-tone chime, read from the same registry, so the two start and stop together, and also listing
 * the waits of panes in other windows and floating panes, whose tone sounds in their own window. It blinks with
 * the chime muted and with the window behind another. Hover says how many wait and who; a click goes to the one waiting
 * longest, and each click after it to the next.
 */
export function WaitingLedStatus(): JSX.Element {
    const waits = createMemo(() => {
        const panes = waitingPanes();
        return ledWaits(panes, waitingApps(), attentionWho, otherWindowWaits(panes, attentionItems(), waitingElsewhere(), attentionWho));
    });
    const present = createMemo(() => waits().length > 0);
    // It comes and goes while a narrow bar may hide its slot, which changes no size the bar watches.
    createEffect(on(present, refitStatusBar, { defer: true }));
    let last: string | undefined;
    const go = async (): Promise<void> => {
        const wait = nextWait(waits(), last);
        last = wait?.key;
        if (wait) await goToSummaryRow(wait.click);
    };
    return (
        <Show when={present()}>
            <StatusChip class="status-waiting-led" onClick={go} data-tip={ledTip(waits())} aria-label={ledTip(waits()).replace(/\n+/g, ". ")}>
                <span class="status-waiting-led__dot" aria-hidden="true" />
                <span class="status-waiting-led__count">{waits().length}</span>
            </StatusChip>
        </Show>
    );
}
