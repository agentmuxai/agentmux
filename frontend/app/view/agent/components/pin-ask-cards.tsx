// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's ask to move or forget one pin, as a card in the asking agent's pane, above its composer (`backend/pin_asks.rs`;
 * the same card dock as an agent's Vault request). srv keeps each ask (`pinasks` event, `pins.asks` RPC) and builds it from
 * its own record of the pin, so the card shows the pin's name, what is trusted now and what would be trusted instead, in plain
 * words, with the agent's reason marked as the agent's. The person answers with one click, which only this window can send
 * (`pins.ask.answer`, by the ask's id and nothing else): Allow changes exactly what the card shows, Don't allow changes nothing.
 * The card goes when srv's list no longer has the ask: answered, replaced by another change for the same pin, or timed out.
 */

import { createEffect, createRoot, createSignal, on, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { paneRequests, type PaneRequestHandle, type PaneRequestProps } from "@/app/store/pane-requests";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { PinAsk } from "@/types/rpc/PinAsk";
import "./vault-request-card/vault-request-card.scss";

export interface PinAskCardProps extends PaneRequestProps {
    ask: PinAsk;
    answer: (allow: boolean) => Promise<void>;
}

/** The word for what a pin holds: a key on the local network, an install through the cloud. */
const whatOf = (ask: PinAsk): string => (ask.kind === "wan" ? t("pinAsk.what.wan") : t("pinAsk.what.lan"));

/** What is trusted: the key or install, with the install behind a key when srv knows it. */
function trusted(ask: PinAsk, value: string, install: string): string {
    const what = whatOf(ask);
    return install ? t("pinAsk.valueInstall", { what, value, install }) : t("pinAsk.value", { what, value });
}

/** The ask: who asks, which name, what is trusted now and instead, what Allow does, and the two answers. */
export function PinAskCard(props: PinAskCardProps): JSX.Element {
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const ask = () => props.ask;
    const moves = () => ask().change === "move";
    const what = () => whatOf(ask());
    const title = () =>
        moves()
            ? t("pinAsk.moveTitle", { agent: ask().agent, name: ask().agent_id })
            : t("pinAsk.forgetTitle", { agent: ask().agent, name: ask().agent_id });
    const respond = async (allow: boolean) => {
        setBusy(true);
        setError(null);
        try {
            await props.answer(allow);
            props.close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
            setBusy(false);
        }
    };
    return (
        <section class="vault-request-card" aria-label={title()} data-testid="pin-ask-card">
            <h3 class="vault-request-card-title">{title()}</h3>
            {/* What changes comes first and the explanation after it: in a short pane the body scrolls, and Allow stays in view. */}
            <div class="vault-request-card-body">
                <p data-testid="pin-ask-now">
                    <strong>{t("pinAsk.now")}:</strong> {trusted(ask(), ask().from, ask().from_install)}
                </p>
                <p data-testid="pin-ask-after">
                    <strong>{t("pinAsk.after")}:</strong>{" "}
                    {moves() ? trusted(ask(), ask().to, ask().to_install) : t("pinAsk.afterNothing", { what: what(), name: ask().agent_id })}
                </p>
                <p data-testid="pin-ask-effect">
                    {moves()
                        ? t("pinAsk.effectMove", { name: ask().agent_id, what: what() })
                        : t("pinAsk.effectForget", { name: ask().agent_id, what: what() })}
                </p>
                <p data-testid="pin-ask-reason">{t("pinAsk.reason", { agent: ask().agent, reason: ask().reason })}</p>
                <p class="warden-manager-dim">{t("pinAsk.intro", { what: what() })}</p>
                <p class="warden-manager-dim">{t("pinAsk.hint")}</p>
                <Show when={error()}>
                    <p role="alert">{error()}</p>
                </Show>
            </div>
            <div class="vault-request-card-actions">
                <Button tone="quiet" disabled={busy()} onClick={() => respond(false)} data-testid="pin-ask-decline">
                    {t("pinAsk.decline")}
                </Button>
                <Button tone="accent" busy={busy()} onClick={() => respond(true)} data-testid="pin-ask-allow">
                    {t("pinAsk.allow")}
                </Button>
            </div>
        </section>
    );
}

const [asks, setAsks] = createSignal<PinAsk[]>([]);

/** The person's answer: srv takes the ask by its id and changes what it holds for that ask, whatever else this window knows. */
async function answerAsk(ask: PinAsk, allow: boolean): Promise<void> {
    await RpcApi.PinsAskAnswerCommand(TabRpcClient, { id: ask.id, allow });
}

function showCard(ask: PinAsk): PaneRequestHandle {
    return paneRequests.push(ask.block_id, {
        source: "pin-ask",
        operatorOnly: true,
        Component: PinAskCard,
        props: { ask, answer: (allow: boolean) => answerAsk(ask, allow) },
        what: ask.change === "move" ? "asks you to change a pin" : "asks you to forget a pin",
        summary: `${ask.agent}: ${ask.change} ${ask.agent_id}`,
    });
}

/** One card per ask of srv's list, in the asking agent's pane, for as long as the list has it; a replaced ask has a new id and a new card. */
function follow(list: () => PinAsk[]): void {
    const shown = new Map<string, PaneRequestHandle>();
    createEffect(
        on(list, (items) => {
            const live = new Set(items.map((ask) => ask.id));
            for (const [id, card] of shown) {
                if (live.has(id)) continue;
                card.close();
                shown.delete(id);
            }
            for (const ask of items) {
                if (!shown.has(ask.id)) shown.set(ask.id, showCard(ask));
            }
        })
    );
}

let started = false;

/** Shows every agent's ask to change a pin as a card in its pane. Call once per window. */
export function startPinAsks(): void {
    if (started) return;
    started = true;
    // An event is newer than the first fetch: once one arrives, the fetch's answer is stale and is dropped.
    let sawEvent = false;
    onMuxEvent(WpsEvent.PinAsks, (data) => {
        sawEvent = true;
        setAsks(data.asks);
    });
    createRoot(() => follow(asks));
    void RpcApi.PinsAsksCommand(TabRpcClient, {})
        .then((found) => {
            if (!sawEvent) setAsks(found.asks);
        })
        .catch((e) => console.log("pin asks: could not load them", e));
}
