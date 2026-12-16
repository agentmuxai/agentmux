// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent that a message AgentMux could not prove reached, as a card in its own pane
 * (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §5): what marked it, the calls it was refused and
 * is waiting to make, and the person's three answers. Allow this call lets exactly that call run once;
 * Don't allow drops it; Clear the mark lets the agent go on. The card is drawn from srv's own record
 * (`turn:gate`), so the agent's words appear only as the short summary of a call, never as a title or a button;
 * it is operator-only, so an agent's UI query, click and keys reach none of it.
 */

import { createSignal, For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { promptClassOf } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";
import { t } from "@/app/i18n/i18n";
import type { PaneRequestProps } from "@/app/store/pane-requests";
import type { TurnGateView } from "@/types/rpc/TurnGateView";
import "./TurnGateCard.scss";

export type TurnGateAnswer = "allow" | "deny" | "clear";

export interface TurnGateCardProps {
    /** The agent's panel as srv last said it; reactive. */
    view: () => TurnGateView;
    /** Give srv the person's answer; `callId` names the call for allow and deny. */
    answer: (answer: TurnGateAnswer, callId: string) => Promise<void>;
}

export function TurnGateCard(props: TurnGateCardProps & PaneRequestProps): JSX.Element {
    const [error, setError] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    const give = async (answer: TurnGateAnswer, callId: string) => {
        setBusy(true);
        setError("");
        try {
            await props.answer(answer, callId);
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        } finally {
            setBusy(false);
        }
    };
    return (
        <section class="turn-gate-card" data-prompt-class={promptClassOf("agent.turn-gate")} aria-label={t("turnGate.label")}>
            <PromptHeader class={promptClassOf("agent.turn-gate")} />
            <h3 class="turn-gate-title">{t("turnGate.title")}</h3>
            <div class="turn-gate-body">
                <p class="turn-gate-from" data-testid="turn-gate-from">
                    {t("turnGate.from", { from: props.view().from, trust: props.view().trust })}
                </p>
                <Show when={props.view().calls.length > 0} fallback={<p>{t("turnGate.nothingYet")}</p>}>
                    <p>{t("turnGate.waiting")}</p>
                    <ul class="turn-gate-calls">
                        <For each={props.view().calls}>
                            {(call) => (
                                <li class="turn-gate-call" data-testid="turn-gate-call">
                                    <strong class="turn-gate-row">{call.row}</strong>
                                    <span class="turn-gate-times">{t("turnGate.times", { count: call.count })}</span>
                                    <code class="turn-gate-summary">{call.summary}</code>
                                    <span class="turn-gate-call-actions">
                                        <Button disabled={busy()} onClick={() => void give("deny", call.id)}>
                                            {t("turnGate.deny")}
                                        </Button>
                                        <Button tone="accent" disabled={busy()} onClick={() => void give("allow", call.id)}>
                                            {t("turnGate.allow")}
                                        </Button>
                                    </span>
                                </li>
                            )}
                        </For>
                    </ul>
                </Show>
                <Show when={error()}>
                    <div class="settings-config-error" role="alert">
                        {error()}
                    </div>
                </Show>
            </div>
            <div class="turn-gate-actions">
                <p class="turn-gate-clear-help">{t("turnGate.clearHelp")}</p>
                <Button tone="danger" disabled={busy()} onClick={() => void give("clear", "")}>
                    {t("turnGate.clear")}
                </Button>
            </div>
        </section>
    );
}
