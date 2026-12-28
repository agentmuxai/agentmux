// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pairing in the host popover (the status bar's network panel): requests to answer, a pairing in progress, the machines that
 * can be asked, and the machines this one is paired with, each with Unpair. The pairing state is read by the always-mounted
 * pill (HostPopover.tsx), so a request that arrives while the panel is closed is seen on the pill; this block only draws it.
 * Spec: docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md sections 4 and 8.
 */

import { followAgentNames, agentRoster } from "@/app/store/agent-names";
import { LanPairingPanel } from "@/app/lan-pairing/lan-pairing-panel";
import { attentionCount, incomingRequests } from "@/app/lan-pairing/lan-pairing-model";
import { createPairingState, pairingAvailable, type PairingState } from "@/app/lan-pairing/lan-pairing-state";
import { t } from "@/app/i18n/i18n";
import { createEffect, createMemo, Show, untrack, type Accessor, type JSX } from "solid-js";
import type { HostPopoverPanelProps } from "./host-popover-state";

/** The pairing state for the pill, or none where this window cannot pair (a browser tab that is not signed in). Call once, under the pill. */
function createPillPairing(): PairingState | undefined {
    return pairingAvailable() ? createPairingState() : undefined;
}

/**
 * The pill's pairing state and the count waiting on the person. Call once, under the pill. `open` is called once for each request to pair
 * that arrives, once `ready` says the pill can open its panel (a request that comes before then is opened for as soon as it does).
 */
export function usePillPairing(ready: () => boolean, open: () => void): { state: PairingState | undefined; waiting: Accessor<number> } {
    const state = createPillPairing();
    openOnNewRequest(state, ready, open);
    return { state, waiting: pairingAttention(state) };
}

/** Calls `open` once for each request to pair that comes in from another computer, so it is seen where its Pair and Ignore are and not left to expire behind a count. */
function openOnNewRequest(state: PairingState | undefined, ready: () => boolean, open: () => void): void {
    const asked = new Set<string>();
    createEffect(() => {
        if (!state || !state.loaded() || state.error() || !ready()) return;
        const fresh = incomingRequests(state.list()).filter((s) => !asked.has(s.sid));
        if (fresh.length === 0) return;
        for (const s of fresh) asked.add(s.sid);
        untrack(open);
    });
}

/** How many things wait on the person: a request to answer, a pairing in progress, a machine trusted before pairing to confirm. */
function pairingAttention(state: PairingState | undefined): Accessor<number> {
    return createMemo(() => (state && state.loaded() && !state.error() ? attentionCount(state.list()) : 0));
}

/** The count on the pill while a pairing waits on the person; it says so for a screen reader and in its tip. */
export function PairingBadge(props: { count: Accessor<number> }): JSX.Element {
    return (
        <Show when={props.count() > 0}>
            <span class="status-pairing-badge" data-testid="status-pairing-badge" data-tip={t("statusBar.pairingWaits", { count: props.count() })} aria-label={t("statusBar.pairingWaits", { count: props.count() })}>
                {props.count()}
            </span>
        </Show>
    );
}

/** The popover's pairing block. */
export function PairingRows(props: { p: HostPopoverPanelProps }): JSX.Element {
    const agents = () => agentRoster().map((a) => ({ id: a.slug || a.id, name: a.name?.trim() || a.slug || a.id }));
    return (
        <Show when={props.p.pairing}>
            {(state) => {
                // The agents to choose from for Share: only a window that can pair needs them.
                followAgentNames();
                return <LanPairingPanel state={state()} peers={props.p.lanInstances} agents={agents} />;
            }}
        </Show>
    );
}
