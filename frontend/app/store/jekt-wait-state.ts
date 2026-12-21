// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the windows know of the messages in the hands of an agent's lead (docs/specs/SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md
 * section 3.4), from srv's `jekt:waiting` events: per pane, the messages the person's card leaves alone (they wait for the lead, or
 * the lead answered them), how many still wait, and the lead's name. The person's card comes only with a Raise: srv stops naming
 * the message, and the card is drawn as it always was. A window that has heard nothing draws the card, so the person is never
 * left without it.
 */

import { createSignal } from "solid-js";

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import type { JektWaitView } from "@/types/rpc/JektWaitView";

interface PaneWait {
    led: ReadonlySet<string>;
    waiting: number;
    lead: string;
    raised: ReadonlySet<string>;
}

const NONE: PaneWait = { led: new Set<string>(), waiting: 0, lead: "", raised: new Set<string>() };

const [panes, setPanes] = createSignal<ReadonlyMap<string, PaneWait>>(new Map());

/** The messages in pane `blockId` that the person's card leaves alone. Tracked. */
export function ledByLeader(blockId: string): ReadonlySet<string> {
    return (panes().get(blockId) ?? NONE).led;
}

/** The messages in pane `blockId` that were passed to the person lately: their card is drawn whenever they arrived. Tracked. */
export function raisedToPerson(blockId: string): ReadonlySet<string> {
    return (panes().get(blockId) ?? NONE).raised;
}

/** How many messages in pane `blockId` still wait for the agent's lead, and the lead's name. Tracked. */
export function waitingForLeader(blockId: string): { count: number; lead: string } {
    const p = panes().get(blockId) ?? NONE;
    return { count: p.waiting, lead: p.lead };
}

/** Record srv's word on one pane. */
export function noteJektWait(view: JektWaitView): void {
    if (!view.block_id) return;
    setPanes((cur) => {
        const next = new Map(cur);
        if (view.led.length === 0 && view.waiting === 0 && view.raised.length === 0) next.delete(view.block_id);
        else next.set(view.block_id, { led: new Set(view.led), waiting: view.waiting, lead: view.lead, raised: new Set(view.raised) });
        return next;
    });
}

let started = false;

/** Follow srv's word on every pane. Call once per window. */
export function startJektWaitState(): void {
    if (started) return;
    started = true;
    onMuxEvent(WpsEvent.JektWaiting, noteJektWait);
}

/** Tests only. */
export function __resetJektWaitState(): void {
    setPanes(new Map());
    started = false;
}
