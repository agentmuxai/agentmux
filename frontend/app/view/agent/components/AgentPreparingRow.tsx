// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Preparing…" with the phase, above the composer, while a container agent's container is started
 * in the background (`preparing.ts`). Not a working turn: it shares the Working row's spinner but
 * has no timer or turn phase, and it does not queue what the user types.
 */
import { t } from "@/app/i18n/i18n";
import { Show, createEffect, createMemo, createSignal, onCleanup, type Accessor, type JSX } from "solid-js";
import { AsciiSpinner } from "@/app/element/AsciiSpinner";
import { PREPARING_RECHECK_MS, preparingNow } from "../preparing";
import { useAgentDormant } from "../agent-dormancy";
import type { DocumentNode } from "../../../agent-model/types";

export function AgentPreparingRow(props: { nodes: Accessor<readonly DocumentNode[]>; enabled: Accessor<boolean>; now?: () => number }): JSX.Element {
    const dormant = useAgentDormant();
    // The give-up age is a time, not a change in the document: while the line is up it is looked at again now and then.
    const [tick, setTick] = createSignal(0);
    const preparing = createMemo(() => {
        tick();
        return props.enabled() ? preparingNow(props.nodes(), (props.now ?? Date.now)()) : null;
    });
    createEffect(() => {
        if (!preparing()) return;
        const id = setInterval(() => setTick((t) => t + 1), PREPARING_RECHECK_MS);
        onCleanup(() => clearInterval(id));
    });
    return (
        <Show when={preparing()}>
            {(p) => (
                <div class="agent-preparing-row" role="status" data-testid="agent-preparing-row">
                    <AsciiSpinner class="agent-preparing-spinner" paused={dormant} />
                    <span class="agent-preparing-title">{t("agentPreparing.title")}</span>
                    <span class="agent-preparing-phase">{p().phase}</span>
                </div>
            )}
        </Show>
    );
}
AgentPreparingRow.displayName = "AgentPreparingRow";
