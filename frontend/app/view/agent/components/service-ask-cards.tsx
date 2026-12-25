// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's proposal to add a service to this install's Jekt registry, as a card in the proposing agent's pane, above its composer
 * (`backend/service_asks.rs`; the same card dock as a pin ask). srv keeps each proposal (`serviceasks` event, `services.asks` RPC)
 * after checking every part of it, so the card shows the service's name, its key, what it may send and to whom, in plain words, with
 * the agent's reason marked as the agent's. The person answers with one click, which only this window can send
 * (`services.ask.answer`, by the proposal's id and nothing else): Allow adds exactly what the card shows, Don't allow adds nothing.
 * The card goes when srv's list no longer has the proposal: answered, replaced by another one from the same agent for the same name,
 * or timed out.
 */

import { Show, type JSX } from "solid-js";
import { promptClassOf } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { paneRequests, type PaneRequestHandle, type PaneRequestProps } from "@/app/store/pane-requests";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { ServiceAsk } from "@/types/rpc/ServiceAsk";
import { createAskFeed, createCardAnswer } from "./ask-feed";
import "./vault-request-card/vault-request-card.scss";

interface ServiceAskCardProps extends PaneRequestProps {
    ask: ServiceAsk;
    answer: (allow: boolean) => Promise<void>;
}

/** Whether a service may send to every agent: the card says so loudly. */
const toAny = (ask: ServiceAsk): boolean => ask.to.includes("*");

/** The agents a service may send to: every agent, or the ones named. */
const recipients = (ask: ServiceAsk): string => (toAny(ask) ? t("serviceAsk.toAny") : ask.to.join(", "));

/** The proposal: who proposes, which service and key, what it may send and to whom, what Allow does, and the two answers. */
function ServiceAskCard(props: ServiceAskCardProps): JSX.Element {
    const { busy, error, answer } = createCardAnswer(() => props.close());
    const ask = () => props.ask;
    const title = () => t("serviceAsk.title", { agent: ask().agent, name: ask().name });
    const respond = (allow: boolean) => answer(() => props.answer(allow));
    return (
        <section class="vault-request-card" data-prompt-class={promptClassOf("pane.service")} aria-label={title()} data-testid="service-ask-card">
            <PromptHeader class={promptClassOf("pane.service")} />
            <h3 class="vault-request-card-title">{title()}</h3>
            {/* What is added comes first and the explanation after it: in a short pane the body scrolls, and Allow stays in view. */}
            <div class="vault-request-card-body">
                <p data-testid="service-ask-key">
                    <strong>{t("serviceAsk.key")}:</strong> {ask().key_id}
                </p>
                <p data-testid="service-ask-sends">
                    <strong>{t("serviceAsk.sends")}:</strong> {ask().kinds.join(", ")}
                </p>
                <p data-testid="service-ask-to">
                    <strong>{t("serviceAsk.to")}:</strong>{" "}
                    <Show when={toAny(ask())} fallback={recipients(ask())}>
                        <strong data-testid="service-ask-to-any">{recipients(ask())}</strong>
                    </Show>
                </p>
                <p data-testid="service-ask-effect">{t("serviceAsk.effect", { name: ask().name, tier: ask().max_tier })}</p>
                <p data-testid="service-ask-reason">{t("serviceAsk.reason", { agent: ask().agent, reason: ask().reason })}</p>
                <p class="warden-manager-dim">{t("serviceAsk.intro")}</p>
                <p class="warden-manager-dim">{t("serviceAsk.hint")}</p>
                <Show when={error()}>
                    <p role="alert">{error()}</p>
                </Show>
            </div>
            <div class="vault-request-card-actions">
                <Button tone="quiet" disabled={busy()} onClick={() => respond(false)} data-testid="service-ask-decline">
                    {t("serviceAsk.decline")}
                </Button>
                <Button tone="accent" busy={busy()} onClick={() => respond(true)} data-testid="service-ask-allow">
                    {t("serviceAsk.allow")}
                </Button>
            </div>
        </section>
    );
}

/** The person's answer: srv takes the proposal by its id and adds what it holds for that id, whatever else this window knows. */
async function answerAsk(ask: ServiceAsk, allow: boolean): Promise<void> {
    await RpcApi.ServicesAskAnswerCommand(TabRpcClient, { id: ask.id, allow });
}

function showCard(ask: ServiceAsk): PaneRequestHandle {
    return paneRequests.push(ask.block_id, {
        source: "service-ask",
        operatorOnly: true,
        Component: ServiceAskCard,
        props: { ask, answer: (allow: boolean) => feed.answer(() => answerAsk(ask, allow)) },
        what: "proposes a service for your Jekt registry",
        summary: `${ask.agent}: service ${ask.name}`,
    });
}

/** One card per proposal of srv's list, in the proposing agent's pane, for as long as the list has it; a replaced one has a new id and a new card. */
const feed = createAskFeed<ServiceAsk, { asks: ServiceAsk[] }>({
    name: "service asks",
    subscribe: (onAnswer) => onMuxEvent(WpsEvent.ServiceAsks, onAnswer),
    fetch: () => RpcApi.ServicesAsksCommand(TabRpcClient, {}),
    listOf: (answer) => answer.asks,
    keyOf: (ask) => ask.id,
    show: showCard,
});

/** Shows every agent's proposal of a service as a card in its pane. Call once per window. */
export function startServiceAsks(): void {
    feed.start();
}
