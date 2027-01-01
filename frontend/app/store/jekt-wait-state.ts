// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the windows know of the messages in the hands of an agent's lead (docs/specs/SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md
 * section 3.4), from srv's `jekt:waiting` events: per pane, the messages the person's card leaves alone (they wait for the lead, or
 * the lead answered them), how many still wait, the lead's name, and the messages passed to the person. The person's card is drawn
 * for those last ones only: a window that has heard nothing asks srv and draws no card until srv names the message.
 */

import { createSignal } from "solid-js";

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { JektWaitView } from "@/types/rpc/JektWaitView";

/** Where the first of two messages under one id stood when the second came, and when. */
export interface Collision {
    first: string;
    at: number;
}

interface PaneWait {
    led: ReadonlySet<string>;
    waiting: number;
    lead: string;
    raised: ReadonlySet<string>;
    collided: ReadonlyMap<string, Collision>;
    failed: ReadonlyMap<string, readonly string[]>;
}

const NONE: PaneWait = { led: new Set<string>(), waiting: 0, lead: "", raised: new Set<string>(), collided: new Map<string, Collision>(), failed: new Map<string, readonly string[]>() };

const [panes, setPanes] = createSignal<ReadonlyMap<string, PaneWait>>(new Map());

/** The messages in pane `blockId` that the person's card leaves alone. Tracked. */
export function ledByLeader(blockId: string): ReadonlySet<string> {
    return (panes().get(blockId) ?? NONE).led;
}

/** The messages in pane `blockId` that were passed to the person lately: their card is drawn whenever they arrived. Tracked. */
export function raisedToPerson(blockId: string): ReadonlySet<string> {
    return (panes().get(blockId) ?? NONE).raised;
}

/** The messages in pane `blockId` passed to the person because two different ones came under their id. Tracked. */
export function collidedIn(blockId: string): ReadonlyMap<string, Collision> {
    return (panes().get(blockId) ?? NONE).collided;
}

/**
 * The failed checks of the messages in pane `blockId` passed to the person, by srv's word for each. Nothing named: srv did not keep whether
 * one failed. A message that failed none is not here. Tracked.
 */
export function failedChecksIn(blockId: string): ReadonlyMap<string, readonly string[]> {
    return (panes().get(blockId) ?? NONE).failed;
}

/** How many messages in pane `blockId` still wait for the agent's lead, and the lead's name. Tracked. */
export function waitingForLeader(blockId: string): { count: number; lead: string } {
    const p = panes().get(blockId) ?? NONE;
    return { count: p.waiting, lead: p.lead };
}

/** How many events have described each pane: a snapshot never overwrites what an event said after it was asked for. */
const heard = new Map<string, number>();

/** Record srv's word on one pane. */
export function noteJektWait(view: JektWaitView): void {
    heard.set(view.block_id, (heard.get(view.block_id) ?? 0) + 1);
    setView(view);
}

function setView(view: JektWaitView): void {
    if (!view.block_id) return;
    setPanes((cur) => {
        const next = new Map(cur);
        if (view.led.length === 0 && view.waiting === 0 && view.raised.length === 0) next.delete(view.block_id);
        else {
            const collided = new Map((view.collided ?? []).map((c): [string, Collision] => [c.msg_id, { first: c.first, at: c.at }]));
            const failed = new Map((view.failed ?? []).map((f): [string, readonly string[]] => [f.msg_id, f.checks]));
            next.set(view.block_id, { led: new Set(view.led), waiting: view.waiting, lead: view.lead, raised: new Set(view.raised), collided, failed });
        }
        return next;
    });
}

/**
 * Ask srv how the panes stand, and tell it which messages of pane `blockId` the person put away (`seen`). srv keeps the broker's last events
 * only, so a window that opens late has heard nothing: this is how it learns what waits for a lead and what was passed to the person.
 * A failure leaves the state as it was.
 */
export async function syncJektWait(blockId = "", seen: readonly string[] = []): Promise<void> {
    const before = new Map(heard);
    try {
        const snapshot = await RpcApi.JektWaitingSyncCommand(TabRpcClient, { block_id: blockId, seen: [...seen] });
        for (const view of snapshot.panes) {
            // What srv said after this call was made is newer than its answer; only a call that put something away is the last word.
            if (seen.length > 0 || heard.get(view.block_id) === before.get(view.block_id)) setView(view);
        }
    } catch (e) {
        console.warn("jekt-wait-state: sync with srv failed", e);
    }
}

/** Put away the cards of the messages in `msgIds` of pane `blockId` that srv passed to the person, so a reload does not bring them back. */
export function putAwayRaised(blockId: string, msgIds: readonly string[]): void {
    const raised = raisedToPerson(blockId);
    const seen = msgIds.filter((id) => raised.has(id));
    if (seen.length > 0) void syncJektWait(blockId, seen);
}

let started = false;

/** Follow srv's word on every pane, and ask how they stand now. Call once per window. */
export function startJektWaitState(): void {
    if (started) return;
    started = true;
    onMuxEvent(WpsEvent.JektWaiting, noteJektWait);
    void syncJektWait();
}

/** Tests only. */
export function __resetJektWaitState(): void {
    setPanes(new Map());
    heard.clear();
    started = false;
}
