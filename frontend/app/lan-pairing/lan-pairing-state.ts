// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the pairing panels (the status bar's network panel and Settings > Devices) read and do: the sessions, the pairings, the machines that tried to reach this one
// and the ones pinned before pairing existed, all from srv's one `lan_pairing` list, and the person's actions on them
// (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md sections 4, 6, 8 and 10). Only the person's own window can make these
// calls: the host relays them (the browser sends its own session), and an agent's key is refused.

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { getApi } from "@/util/app-api";
import { batch, createSignal, getOwner, onCleanup, type Accessor } from "solid-js";
import { createStore, reconcile } from "solid-js/store";

export type SessionPhase = "hello" | "exchange" | "code" | "relation" | "sealing" | "done" | "failed";
export type Relation = "own" | "other";

/** One pairing in progress or one that failed (kept ten minutes, so a failed attempt is never silent). */
export interface PairSession {
    sid: string;
    role: "asking" | "asked";
    phase: SessionPhase;
    install_id: string;
    person_id: string;
    name: string;
    host: string;
    /** The other computer proved it holds this computer's account (a proof only that account has, not the public person id). */
    same_account: boolean;
    mode: "type" | "compare";
    /** Set only where the person is meant to read it off this screen. */
    code: string | null;
    tries_left: number;
    my_relation: Relation | null;
    their_relation: Relation | null;
    failed: string | null;
    /** Epoch seconds. */
    expires_at: number;
}

/** A machine this one is paired with. */
export interface Pairing {
    install_id: string;
    host: string;
    person_id: string;
    /** What that machine says its person is called: a claim, shown as one. */
    name: string;
    /** What this person calls them here. */
    nickname: string;
    relation: Relation;
    made: "code" | "hand";
    paired_at: number;
    last_seen_at: number;
    /** The agents of this machine that this person's machine may reach. */
    shared: string[];
    shared_with_me: string[];
}

/** A machine that was refused, and how many times. */
export interface Refusal {
    install_id: string;
    count: number;
    last_at: number;
    reason: string;
}

/** A machine pinned before pairing existed, waiting for the person's word. */
export interface LegacyPeer {
    install_id: string;
    host: string;
    agents: string[];
    state: "legacy" | "unpaired";
    why: string;
    /** Epoch seconds: the day its grace ends. */
    ends_at: number;
}

export interface PairingList {
    me: { install_id: string; person_id: string; name: string };
    sessions: PairSession[];
    pairings: Pairing[];
    refusals: Refusal[];
    legacy: LegacyPeer[];
}

export type PairingAction = {
    action: string;
    sid?: string;
    install_id?: string;
    code?: string;
    same?: boolean;
    relation?: Relation;
    nickname?: string;
    name?: string;
    agents?: string[];
};

/** Whether this window can make the person's calls: a desktop window (the host relays them) or a signed-in browser tab. Anywhere else the panels are not there. */
export function pairingAvailable(): boolean {
    return typeof getApi()?.approvals?.lanPairing === "function";
}

/** Make one of the person's calls to srv. Rejects with srv's own sentence when it refused. */
async function pairingAct<T = unknown>(args: PairingAction): Promise<T> {
    const relay = getApi()?.approvals?.lanPairing;
    if (typeof relay !== "function") throw new Error("This window cannot pair machines.");
    return (await relay(args as Record<string, unknown>)) as T;
}

/** A new one each time: the store writes into what it is given. */
const emptyList = (): PairingList => ({ me: { install_id: "", person_id: "", name: "" }, sessions: [], pairings: [], refusals: [], legacy: [] });

export interface PairingState {
    list: Accessor<PairingList>;
    /** Whether the first read has come back. */
    loaded: Accessor<boolean>;
    /** The words of the last read that failed, or "". */
    error: Accessor<string>;
    refresh(): Promise<void>;
    /** The call the panels make with, so one state serves reads and actions alike. */
    act(args: PairingAction): Promise<unknown>;
}

/**
 * The list, read now and again at each `lan:pairing` event. Call once under a component (or a root); the subscription ends with its owner.
 * `act` is the call to srv, so a test can stand in for it.
 */
export function createPairingState(act: (args: PairingAction) => Promise<unknown> = pairingAct, subscribe = true): PairingState {
    const [list, setList] = createStore<PairingList>(emptyList());
    // Each read is matched with the last one by id, so a row on screen stays the same row, with what the person has open or typed in it.
    const take = (next: PairingList) =>
        batch(() => {
            setList("me", reconcile(next.me));
            setList("sessions", reconcile(next.sessions, { key: "sid" }));
            setList("pairings", reconcile(next.pairings, { key: "install_id" }));
            // No key: a refusal may name no machine, and its line holds nothing of the person's.
            setList("refusals", reconcile(next.refusals, { key: null }));
            setList("legacy", reconcile(next.legacy, { key: "install_id" }));
        });
    const [loaded, setLoaded] = createSignal(false);
    const [error, setError] = createSignal("");
    let reading = false;
    let again = false;
    const refresh = async (): Promise<void> => {
        // One read at a time; an event that comes during one asks for another when it ends.
        if (reading) {
            again = true;
            return;
        }
        reading = true;
        try {
            const next = (await act({ action: "list" })) as Partial<PairingList> | null;
            take({ ...emptyList(), ...(next ?? {}) });
            setError("");
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        } finally {
            reading = false;
            setLoaded(true);
        }
        if (again) {
            again = false;
            await refresh();
        }
    };
    if (subscribe) {
        const off = onMuxEvent(WpsEvent.LanPairing, () => void refresh());
        if (getOwner()) onCleanup(off);
    }
    void refresh();
    return { list: () => list, loaded, error, refresh, act };
}
