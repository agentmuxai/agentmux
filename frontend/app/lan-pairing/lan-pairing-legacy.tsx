// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The first-start panel (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 10): every machine this one trusted before
// pairing existed, with the agents pinned for it and the day its grace ends, and the person's word on each. It stays in the status bar's network panel, inside it
// and not over it, until the list is empty.

import { Button } from "@/app/element/ui";
import { Notice } from "@/app/element/ui/Notice";
import { t } from "@/app/i18n/i18n";
import { For, Show, type JSX } from "solid-js";
import type { PairingActor } from "./lan-pairing-actor";
import { dayOf } from "./lan-pairing-model";
import type { LegacyPeer } from "./lan-pairing-state";

function LegacyRow(props: { peer: LegacyPeer; actor: PairingActor; /** Whether the machine is on the network now, so it can be asked to pair. */ onNetwork: boolean }): JSX.Element {
    const host = () => props.peer.host || props.peer.install_id;
    const say = (action: "legacy_mine" | "legacy_other" | "legacy_unpair") => props.actor.run({ action, install_id: props.peer.install_id });
    return (
        <div class="lan-pair-row" data-testid="lan-pair-legacy-row">
            <div class="lan-pair-line">
                <span class="lan-pair-who">{host()}</span>
                <Show when={props.peer.agents.length > 0}>
                    <span class="lan-pair-note">{t("lanPairing.pinnedAgents", { agents: props.peer.agents.join(", ") })}</span>
                </Show>
            </div>
            <Show
                when={props.peer.state === "legacy"}
                fallback={
                    <>
                        <div class="lan-pair-note">{t("lanPairing.trustedBefore", { host: host() })}</div>
                        <div class="lan-pair-actions">
                            <Show when={!props.onNetwork}>
                                <span class="lan-pair-note">{t("lanPairing.notOnNetwork")}</span>
                            </Show>
                            <Button
                                tone="accent"
                                disabled={!props.onNetwork || props.actor.busy()}
                                onClick={() => props.actor.run({ action: "ask", install_id: props.peer.install_id })}
                            >
                                {t("lanPairing.pair")}
                            </Button>
                            <Button disabled={props.actor.busy()} onClick={() => say("legacy_unpair")}>
                                {t("lanPairing.forget")}
                            </Button>
                        </div>
                    </>
                }
            >
                <div class="lan-pair-note">{t("lanPairing.graceEnds", { day: dayOf(props.peer.ends_at) })}</div>
                <div class="lan-pair-actions">
                    <Button tone="accent" disabled={props.actor.busy()} onClick={() => say("legacy_mine")}>
                        {t("lanPairing.mine")}
                    </Button>
                    <Button disabled={props.actor.busy()} onClick={() => say("legacy_other")}>
                        {t("lanPairing.someoneElses")}
                    </Button>
                    <Button disabled={props.actor.busy()} onClick={() => say("legacy_unpair")}>
                        {t("lanPairing.unpair")}
                    </Button>
                </div>
            </Show>
        </div>
    );
}

/** The machines pinned before pairing existed. Shows nothing when there are none. */
export function LegacyPanel(props: { peers: LegacyPeer[]; actor: PairingActor; onNetwork: (installId: string) => boolean }): JSX.Element {
    return (
        <Show when={props.peers.length > 0}>
            <div class="lan-pair-panel lan-pair-legacy" role="group" aria-label={t("lanPairing.legacyAria")} data-testid="lan-pair-legacy">
                <div class="lan-pair-ask">{t("lanPairing.legacyTitle", { count: props.peers.length })}</div>
                <div class="lan-pair-note">{t("lanPairing.legacyBody")}</div>
                <Show when={props.actor.error()}>
                    <Notice tone="danger" onDismiss={props.actor.clearError}>
                        {props.actor.error()}
                    </Notice>
                </Show>
                <For each={props.peers}>{(peer) => <LegacyRow peer={peer} actor={props.actor} onNetwork={props.onNetwork(peer.install_id)} />}</For>
            </div>
        </Show>
    );
}
