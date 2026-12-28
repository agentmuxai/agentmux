// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pairing section of the status bar's network panel (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md sections 4, 8 and 10): requests to answer, a pairing
// in progress, the machines this one is paired with, who tried to reach it and was refused, and the first-start
// panel for what was trusted before pairing existed. It sits in the panel's flow and covers nothing; with nothing to say it is
// not there.

import "./lan-pairing.scss";
import { t } from "@/app/i18n/i18n";
import { lanInstancesAtom } from "@/app/store/global";
import { formatRelativeTime } from "@/util/format-time";
import { createMemo, For, Show, type JSX, createEffect, on } from "solid-js";
import type { LanInstance } from "@/types/rpc/LanInstance";
import { useTick } from "@/app/hook/useTick";
import { AccountComputers, createComputers, REREAD_MS } from "./lan-computers";
import { createActor, type PairingActor } from "./lan-pairing-actor";
import { LegacyPanel } from "./lan-pairing-legacy";
import { activeSessions, failedSessions, incomingRequests, refusalLines, withPeerHost } from "./lan-pairing-model";
import { PairedRow, type ShareAgent } from "./lan-pairing-row";
import { FailedLine, RequestPanel, SessionPanel } from "./lan-pairing-session";
import { createPairingState, pairingAvailable, type PairingState } from "./lan-pairing-state";

/** Who tried to reach this machine and was refused: a count and the last reason, never what they sent. */
function Refusals(props: { state: PairingState; peers: () => readonly LanInstance[] }): JSX.Element {
    const lines = createMemo(() => refusalLines(props.state.list(), props.peers()));
    return (
        <For each={lines()}>
            {({ refusal, host }) => (
                <div class="lan-pair-note lan-pair-refused" data-testid="lan-pair-refused">
                    {t("lanPairing.triedToReach", { host: host || refusal.install_id || t("lanPairing.aMachine"), count: refusal.count })}{" "}
                    {formatRelativeTime(refusal.last_at * 1000, Date.now())}
                </div>
            )}
        </For>
    );
}

export function LanPairingPanel(props: {
    /** This machine's agents, for Share. */
    agents: () => ShareAgent[];
    /** The machines the network shows; the live list unless a test gives one. */
    peers?: () => readonly LanInstance[];
    state?: PairingState;
}): JSX.Element {
    const peers = props.peers ?? lanInstancesAtom;
    const state = props.state ?? (pairingAvailable() ? createPairingState() : undefined);
    if (!state) return <></>;
    const actor = createActor(state);
    const computers = createComputers(peers);
    // When a computer was last seen is as true as the last read.
    const tick = useTick(REREAD_MS);
    createEffect(on(tick, () => void state.refresh(), { defer: true }));
    const list = state.list;
    const requests = createMemo(() => incomingRequests(list()).map((s) => withPeerHost(s, peers())));
    const active = createMemo(() => activeSessions(list()).map((s) => withPeerHost(s, peers())));
    const failed = createMemo(() => failedSessions(list()).map((s) => withPeerHost(s, peers())));
    const onNetwork = (installId: string) => peers().some((p) => p.install_id === installId);
    const anything = createMemo(
        () =>
            requests().length + active().length + failed().length + list().pairings.length + list().refusals.length + list().legacy.length > 0 ||
            computers.all().length > 0
    );
    return (
        <Show when={state.loaded() && !state.error() && anything()}>
            <section class="lan-pair-section" aria-label={t("lanPairing.sectionAria")} data-testid="lan-pair-section" data-operator-only="">
                <For each={requests()}>{(s) => <RequestPanel s={s} actor={actor} />}</For>
                <For each={active()}>{(s) => <SessionPanel s={s} actor={actor} />}</For>
                <For each={failed()}>{(s) => <FailedLine s={s} actor={actor} onNetwork={onNetwork(s.install_id)} />}</For>
                <LegacyPanel peers={list().legacy} actor={actor} onNetwork={onNetwork} />
                <Show when={list().pairings.length > 0}>
                    <div class="lan-pair-heading">{t("lanPairing.pairedHeading")}</div>
                    <For each={list().pairings}>{(p) => <PairedRow p={p} actor={actor} agents={props.agents()} computers={computers} />}</For>
                </Show>
                <AccountComputers computers={computers} />
                <Refusals state={state} peers={peers} />
            </section>
        </Show>
    );
}
