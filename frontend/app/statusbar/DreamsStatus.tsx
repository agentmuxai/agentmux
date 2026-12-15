// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's dreams item (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §7a.1).
 * Quiet while nothing runs and nothing counts down. Otherwise it says how many dreams run and how many agents are
 * counting down to retirement, with the time left on the first; a narrow bar shows one icon and the total
 * (StatusBar.scss). A click opens what applies: the Dreams list while one runs, else My Agents, where the countdown has
 * its Keep. It makes no sound: every state it shows has a row the person can find. The counts are srv's, read by
 * `dreams-pulse.ts` when they change.
 */
import { createEffect, createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import { agentPickerBlockDef } from "@/app/view/agent/agent-picker-blockdef";
import { t } from "@/app/i18n/i18n";
import { openPane } from "@/app/store/palette-open-pane";
import { openMemory } from "@/app/store/section-panes";
import { dreamsPulse, pulseShown, startDreamsPulse, timeLeft } from "./dreams-pulse";
import { StatusChip } from "./StatusChip";

/** The time left on the first countdown, as the person reads it. */
function leftText(endsAtMs: number, now: number): string {
    const left = timeLeft(endsAtMs, now);
    return t(left.unit === "hours" ? "statusbar.dreams.hours" : "statusbar.dreams.minutes", { n: String(left.n) });
}

export const DreamsStatus = (): JSX.Element => {
    onMount(startDreamsPulse);
    // The countdown's text moves by the minute; this clock runs only while one counts down.
    const [tick, setTick] = createSignal(0);
    createEffect(() => {
        if (dreamsPulse().retiring === 0) return;
        const timer = setInterval(() => setTick((n) => n + 1), 60_000);
        onCleanup(() => clearInterval(timer));
    });
    const open = async (): Promise<void> => {
        if (dreamsPulse().running > 0) return openMemory("dreams");
        // The picker pane, as the bar's Agent button opens it (the open of the bare view finds no pane to show when none is open).
        await openPane(agentPickerBlockDef());
    };
    // The clock is read when the text is drawn, never kept: a text drawn right after a countdown starts is not an old tick's.
    const left = () => {
        tick();
        const at = Date.now();
        return leftText(dreamsPulse().endsAtMs ?? at, at);
    };
    const retiringText = () => t("statusbar.dreams.retiring", { n: String(dreamsPulse().retiring), left: left() });
    const tip = () => {
        const p = dreamsPulse();
        const parts: string[] = [];
        if (p.running > 0) parts.push(t("statusbar.dreams.tipRunning", { n: String(p.running) }));
        if (p.retiring > 0) parts.push(t("statusbar.dreams.tipRetiring", { n: String(p.retiring), left: left() }));
        return parts.join(" ");
    };
    return (
        <Show when={pulseShown(dreamsPulse())}>
            <StatusChip class="status-dreams" onClick={open} data-tip={tip()} aria-label={tip()} data-testid="status-dreams">
                <i class="fa-solid fa-moon status-icon" aria-hidden="true" />
                <span class="status-dreams-full">
                    <Show when={dreamsPulse().running > 0}>
                        <span data-testid="status-dreams-running">{t("statusbar.dreams.running", { n: String(dreamsPulse().running) })}</span>
                    </Show>
                    <Show when={dreamsPulse().retiring > 0}>
                        <span data-testid="status-dreams-retiring">{retiringText()}</span>
                    </Show>
                </span>
                <span class="status-dreams-total" aria-hidden="true">
                    {dreamsPulse().running + dreamsPulse().retiring}
                </span>
            </StatusChip>
        </Show>
    );
};

DreamsStatus.displayName = "DreamsStatus";
