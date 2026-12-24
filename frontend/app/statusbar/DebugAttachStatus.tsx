// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { debugAttach, minutesLeft, startDebugAttach, stopDebugAttach } from "@/app/store/debug-attach";
import { StatusChip } from "./StatusChip";

/**
 * An agent is attached to this instance, read-only (the Debug tool): the chip says who and for how long, and one click on it
 * ends the attach at once. It shows nowhere else but while an attach is on, in every window.
 */
const DebugAttachStatus = (): JSX.Element => {
    const [now, setNow] = createSignal(Date.now());
    onMount(() => {
        startDebugAttach();
        const timer = setInterval(() => setNow(Date.now()), 15000);
        onCleanup(() => clearInterval(timer));
    });
    const who = () => debugAttach().leases.map((l) => l.agent).join(", ");
    const left = () => Math.max(...debugAttach().leases.map((l) => minutesLeft(l, debugAttach().readAt, now())), 0);
    const tip = () => t("debugAttach.tip", { who: who(), minutes: left() });
    return (
        <Show when={debugAttach().leases.length > 0}>
            <StatusChip
                data-tip={tip()}
                aria-label={tip()}
                onClick={() => stopDebugAttach().catch((e) => console.warn("[debug-attach] couldn't stop", e))}
            >
                <i class="fa-solid fa-gauge-high status-icon" style={{ color: "var(--warning-text-color)" }} />
                <span style={{ color: "var(--warning-text-color)" }}>{t("debugAttach.label", { who: who(), minutes: left() })}</span>
            </StatusChip>
        </Show>
    );
};

DebugAttachStatus.displayName = "DebugAttachStatus";

export { DebugAttachStatus };
