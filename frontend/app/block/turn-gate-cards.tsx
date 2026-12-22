// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Follows srv's `turn:gate` events and keeps one card in the pane of each agent that needs the person
 * (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §5). The card is open from the moment the agent is marked
 * (a parked agent shows it when its pane opens, and its wait shows as the badge on its Swarm row), lists the calls it was
 * refused as they come, and goes when the mark is lifted. The person's answer goes to srv the one way it can, through
 * `turn.gate.answer`, which srv accepts only from the AgentMux window; the card is operator-only, so an agent's UI query,
 * click and keys reach none of it.
 */

import { createSignal, type Setter } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { paneRequests, type PaneRequestHandle } from "@/app/store/pane-requests";
import { RpcApi } from "@/app/store/rpc-api";
import { noteTurnGateMarked, turnGateMode } from "@/app/store/turn-gate-state";
import { TabRpcClient } from "@/app/store/rpc-util";
import { TurnGateCard, type TurnGateAnswer } from "@/app/view/agent/components/TurnGateCard";
import type { TurnGateView } from "@/types/rpc/TurnGateView";

const shown = new Map<string, { handle: PaneRequestHandle; set: Setter<TurnGateView> }>();

function answer(blockId: string, what: TurnGateAnswer, callId: string): Promise<void> {
    return RpcApi.TurnGateAnswerCommand(TabRpcClient, { block_id: blockId, answer: what, call_id: callId }).then(() => {});
}

function drop(blockId: string): void {
    const s = shown.get(blockId);
    if (!s) return;
    shown.delete(blockId);
    s.handle.close();
}

function apply(view: TurnGateView): void {
    if (!view.block_id) return;
    noteTurnGateMarked(view.block_id, view.status !== "cleared");
    if (view.status === "cleared") return drop(view.block_id);
    // Under `shadow` the Swarm says the agent is marked and nothing waits for the person, so there is no card.
    if (turnGateMode() !== "enforce") return;
    const open = shown.get(view.block_id);
    if (open) return void open.set(view);
    const [current, set] = createSignal(view);
    const handle = paneRequests.push(view.block_id, {
        source: "turn-gate",
        // The person's answer to an agent that a message could not be proven reached: an agent never presses it.
        operatorOnly: true,
        Component: TurnGateCard,
        props: { view: current, answer: (what: TurnGateAnswer, callId: string) => answer(view.block_id, what, callId) },
        summary: t("turnGate.summary"),
        text: t("turnGate.notification"),
        what: t("turnGate.what"),
        kind: "consent",
    });
    shown.set(view.block_id, { handle, set });
}

let started = false;

/** Keep a card in the pane of each agent that needs the person. Call once per window. */
export function startTurnGateCards(): void {
    if (started) return;
    started = true;
    onMuxEvent(WpsEvent.TurnGate, apply);
}

/** Tests only. */
export function __resetTurnGateCards(): void {
    for (const id of [...shown.keys()]) drop(id);
    started = false;
}
