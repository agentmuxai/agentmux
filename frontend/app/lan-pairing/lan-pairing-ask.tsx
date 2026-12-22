// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The computers on the network that can be asked to pair: one line each with a Pair button. Opened from "Pair a computer" in the network
// panel's Pair block (statusbar/PairChooser.tsx).

import "./lan-pairing.scss";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createMemo, For, Show, type JSX } from "solid-js";
import type { LanInstance } from "@/types/rpc/LanInstance";
import type { PairingActor } from "./lan-pairing-actor";
import { askable, peerDetail } from "./lan-pairing-model";
import type { PairingState } from "./lan-pairing-state";

/** The computers that can be asked now: on the network, announcing an install, neither paired nor in a pairing. */
export function askableNow(state: PairingState | undefined, peers: () => readonly LanInstance[]): LanInstance[] {
    return state && state.loaded() && !state.error() ? askable(peers(), state.list()) : [];
}

export function AskRows(props: { state: PairingState; actor: PairingActor; peers: () => readonly LanInstance[]; onAsked: () => void }): JSX.Element {
    // Only from a list that was read: before the first answer, or after a failed one, the list is empty and every paired computer would look askable.
    const peers = createMemo(() => askableNow(props.state, props.peers));
    const known = () => props.state.loaded() && !props.state.error();
    return (
        <Show
            when={peers().length > 0}
            fallback={
                <Show when={known()}>
                    <div class="lan-pair-note" data-testid="lan-pair-none">{t("lanPairing.noneToAsk")}</div>
                </Show>
            }
        >
            <div class="lan-pair-ask-list">
                <For each={peers()}>
                    {(peer) => (
                        <div class="lan-pair-line" data-testid="lan-pair-askable">
                            <span class="lan-pair-who">{peer.hostname || peer.address}</span>
                            <span class="lan-pair-note">{peerDetail(peer)}</span>
                            <span class="lan-pair-spacer" />
                            <Button
                                tone="accent"
                                disabled={props.actor.busy()}
                                aria-label={t("lanPairing.pairWithAria", { name: peer.hostname || peer.address })}
                                onClick={async () => {
                                    // The flow closes only when the ask went out; a refusal stays on screen with its words.
                                    const asked = await props.actor.run({ action: "ask", install_id: peer.install_id ?? "" });
                                    if (asked !== undefined) props.onAsked();
                                }}
                            >
                                {t("lanPairing.pair")}
                            </Button>
                        </div>
                    )}
                </For>
            </div>
        </Show>
    );
}
