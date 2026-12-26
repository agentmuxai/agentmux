// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The host popover's AgentMux Away block (host-popover-away.tsx): the one-time code a person gets from "Pair a browser", the
 * browsers paired from this computer, and what Disconnect does. Every call is the person's own gesture in this window; srv
 * refuses any other caller.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AwayPairingInfo } from "@/types/rpc/AwayPairingInfo";
import { createMemo, createSignal, onCleanup } from "solid-js";
import { createStore, reconcile } from "solid-js/store";

/** The setting that turns AgentMux Away on for this computer. Absent means off. */
export const AWAY_SETTING = "away:allow";

/** How often the list is read while a code is showing, so a browser that just paired appears without a click. */
export const WATCH_MS = 4000;

/** How often the list is read while the panel shows a live pairing and no code is showing: slower than for a code. */
export const WAITING_MS = 10_000;

/** How long "It matches" waits after a check code appears or changes, or anything in the panel moves, so a click is for what the person has read. */
export const SETTLE_MS = 1000;

/** How many more times the list is read for a disconnected pairing that is still in it. */
const ENDING_READS = 2;

/** A pairing code on screen: what to type, and the unix ms its time is up. */
export type AwayCode = { code: string; expiresAt: number };

/** Minutes and seconds left, as `1:42`. */
export function countdownText(ms: number): string {
    const total = Math.max(0, Math.ceil(ms / 1000));
    return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

/** The words of a refusal, without srv's class prefix (`FORBIDDEN: …`). */
export function refusalText(e: unknown): string {
    const text = e instanceof Error ? e.message : String(e);
    return text.replace(/^[A-Z_]+:\s*/, "");
}

/** Turns AgentMux Away on or off for this computer. Resolves to an error text, or null when it went through. */
export async function setAwayAllowed(on: boolean): Promise<string | null> {
    try {
        await RpcApi.SetConfigCommand(TabRpcClient, { [AWAY_SETTING]: on } as any);
        return null;
    } catch (e) {
        return refusalText(e);
    }
}

/**
 * Whether a pairing can still change without the person doing anything here, so the list is read again for it: its check code
 * comes, or the browser ends it (a confirmed one too). One that can't finish, or was stopped for safety, only waits for the person.
 */
const isLive = (p: AwayPairingInfo): boolean => !p.revoked && !p.ended_here && !p.pair_again && !p.stopped_for_safety;

/** The list as it came, but with the rows already on screen in the order they have there, and new ones after them. */
function inPlace(onScreen: AwayPairingInfo[], next: AwayPairingInfo[]): AwayPairingInfo[] {
    const byId = new Map(next.map((p) => [p.pairing_id, p]));
    const kept = onScreen.flatMap((p) => byId.get(p.pairing_id) ?? []);
    const had = new Set(kept.map((p) => p.pairing_id));
    return [...kept, ...next.filter((p) => !had.has(p.pairing_id))];
}

/** What decides a row's height: which pairing it is, and which of its lines show. */
const rowShape = (p: AwayPairingInfo): string =>
    [p.pairing_id, p.revoked, p.ended_here, p.stopped_for_safety, p.pair_again, p.confirmed, !!p.check_code, !!p.stopped_device].join(",");

/** One read of the list after `WAITING_MS`. Starting it again, or stopping it, drops the one not yet made. */
function createLaterRead(read: () => void) {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = () => {
        if (timer !== undefined) clearTimeout(timer);
        timer = undefined;
    };
    const start = () => {
        stop();
        timer = setTimeout(read, WAITING_MS);
    };
    return { start, stop };
}

/** The person's gestures on a pairing. Each is the call, its refusal shown if there is one, then the list read again. */
function createGestures(setError: (text: string | null) => void, refresh: () => Promise<void>, expectEnding: () => void, dismissed: (pairingId: string) => void) {
    const act = async (call: () => Promise<unknown>): Promise<void> => {
        setError(null);
        try {
            await call();
        } catch (e) {
            setError(refusalText(e));
        }
        await refresh();
    };

    const end = (pairingId: string, how: { mismatch?: true; dismiss?: true } = {}) => {
        expectEnding();
        return act(async () => {
            await RpcApi.AwayRevokeCommand(TabRpcClient, { pairing_id: pairingId, ...how });
            if (how.dismiss) dismissed(pairingId);
        });
    };

    /** "Disconnect": ends one pairing. One that was stopped for safety meanwhile stays listed, saying so. */
    const disconnect = (pairingId: string) => end(pairingId);

    /** Ends a pairing whose row says it was stopped for safety, and takes it off the list. */
    const dismiss = (pairingId: string) => end(pairingId, { dismiss: true });

    /** "It matches": the person compared the check codes. srv works the code out again from the cloud's list before it confirms. */
    const confirm = (pairingId: string, shown: string) => act(() => RpcApi.AwayConfirmCommand(TabRpcClient, { pairing_id: pairingId, code: shown }));

    /** "It doesn't match": the codes differ, so this pairing is ended for good (srv logs it as a possible interception). */
    const noMatch = (pairingId: string) => end(pairingId, { mismatch: true });

    /** "Allow viewing": lets a browser whose viewing the person stopped watch again. */
    const allowViewing = (deviceId: string) => act(() => RpcApi.ViewerStopWatchingCommand(TabRpcClient, { device_id: deviceId, resume: true }));

    return { disconnect, dismiss, confirm, noMatch, allowViewing };
}

/**
 * The browsers paired from this computer, and when the list of them is read. `codeShows` says whether a pairing code is on
 * screen; `generation` changes when AgentMux Away is turned off or the block goes away.
 */
function createPairedList(allowed: () => boolean, codeShows: () => boolean, generation: () => number) {
    // Kept by pairing id: a row is the same one from read to read, and only what changed in it is drawn again.
    const [list, setList] = createStore<{ rows: AwayPairingInfo[] }>({ rows: [] });
    const pairings = () => list.rows;
    const [listError, setListError] = createSignal<string | null>(null);
    const later = createLaterRead(() => void refresh());

    // Reads of the list, numbered as they are asked: an answer older than the one on screen is dropped, so a slow read from
    // before a Disconnect cannot put the browser back.
    let asked = 0;
    let shown = 0;
    let endingReads = ENDING_READS;

    /**
     * Nothing here is told when a browser sends its key or ends its pairing: the list is read again while one is live. With a
     * code on screen the watch is already reading it, and with AgentMux Away off nothing is read again. A disconnected pairing
     * that is still in the list is read for a few times more, so its row goes by itself when the list catches up.
     */
    const readWhileLive = () => {
        if (!allowed() || codeShows()) return later.stop();
        if (pairings().some(isLive)) return later.start();
        if (endingReads === 0 || !pairings().some((p) => p.ended_here)) return later.stop();
        endingReads--;
        later.start();
    };
    const expectEnding = () => {
        endingReads = ENDING_READS;
    };

    /** Reads the browsers paired from this computer. A failure is said, so the list is never silently empty; the list stays as it was. */
    const refresh = async (): Promise<void> => {
        const started = generation();
        const mine = ++asked;
        // Also dropped: an answer that comes after the setting was turned off or the block went away.
        const stale = () => started !== generation() || mine < shown;
        try {
            const out = await RpcApi.AwayPairingsCommand(TabRpcClient);
            if (stale()) return;
            shown = mine;
            const unread = out.list_error;
            setListError(unread ? refusalText(unread) : null);
            // A disconnected pairing goes from the list, but one stopped for safety stays until the person has seen why.
            const next = out.pairings.filter((p) => !p.revoked || p.stopped_for_safety).map((p) => ({ ...p }));
            // The cloud's list could not be read: only the stopped ones came, and the other rows stay as they were.
            if (unread) next.push(...pairings().filter((p) => !p.stopped_for_safety && !next.some((n) => n.pairing_id === p.pairing_id)).map((p) => ({ ...p })));
            // While a code is on screen no row changes place.
            const held = !!unread || codeShows() || pairings().some((p) => p.check_code && !p.confirmed);
            setList("rows", reconcile(held ? inPlace(pairings(), next) : next, { key: "pairing_id" }));
        } catch (e) {
            if (stale()) return;
            setListError(refusalText(e));
        }
        readWhileLive();
    };

    /** The person dismissed a pairing stopped for safety: its row goes now, also when the list can't be read again. */
    const dismissed = (pairingId: string) => setList("rows", (rows) => rows.filter((p) => p.pairing_id !== pairingId || !p.stopped_for_safety));

    return { pairings, dismissed, listError, setListError, refresh, expectEnding, stopReading: later.stop };
}

/** The block's state. Call it once inside the component: its timers end with the component. */
export function createAwayPanel(allowed: () => boolean, now: () => number = Date.now) {
    const [code, setCode] = createSignal<AwayCode | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    // The switch's own failure shows under it, apart from a pairing's.
    const [switchError, setSwitchError] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);
    // Milliseconds left on the code on screen; ticks each second.
    const [left, setLeft] = createSignal(0);
    let tick: ReturnType<typeof setInterval> | undefined;
    let expiry: ReturnType<typeof setTimeout> | undefined;
    let watch: ReturnType<typeof setInterval> | undefined;

    const stopTimers = () => {
        if (expiry !== undefined) clearTimeout(expiry);
        if (watch !== undefined) clearInterval(watch);
        if (tick !== undefined) clearInterval(tick);
        expiry = watch = tick = undefined;
    };
    // Bumped when AgentMux Away is turned off or the block goes away: an answer that comes after that is dropped.
    let generation = 0;
    const { pairings, dismissed, listError, setListError, refresh, expectEnding, stopReading } = createPairedList(
        allowed,
        () => code() !== null,
        () => generation,
    );
    // Changes only when something in the panel moves: a line or a code comes or goes, or a row does or gets another shape.
    const layout = createMemo(() => JSON.stringify([code() !== null, switchError(), error(), listError(), pairings().map(rowShape)]));
    onCleanup(() => {
        generation++;
        stopTimers();
        stopReading();
    });

    /** Drops the code from the screen: its time is up, or AgentMux Away was turned off. */
    const clearCode = () => {
        stopTimers();
        setCode(null);
    };

    /** "Pair a browser": asks for a code and shows it until its time is up. */
    const pair = async (): Promise<void> => {
        if (busy()) return;
        setBusy(true);
        setError(null);
        const started = generation;
        try {
            const out = await RpcApi.AwayOfferCommand(TabRpcClient);
            // Turned off, or the panel closed, while the code was being made: nothing is shown and no timer starts.
            if (started !== generation) return;
            stopTimers();
            setCode({ code: out.code, expiresAt: out.expires_at });
            setLeft(Math.max(0, out.expires_at - now()));
            tick = setInterval(() => setLeft(Math.max(0, out.expires_at - now())), 1000);
            expiry = setTimeout(
                () => {
                    clearCode();
                    void refresh();
                },
                Math.max(0, out.expires_at - now())
            );
            watch = setInterval(() => void refresh(), WATCH_MS);
            // The new code ended any earlier unfinished pairing: its row says so now, not at the next read.
            void refresh();
        } catch (e) {
            if (started === generation) setError(refusalText(e));
        } finally {
            setBusy(false);
        }
    };

    const { disconnect, dismiss, confirm, noMatch, allowViewing } = createGestures(setError, refresh, expectEnding, dismissed);

    /** AgentMux Away is off: no code and no polling. The paired browsers stay listed, to be disconnected. */
    const turnedOff = () => {
        generation++;
        clearCode();
        stopReading();
        setError(null);
        setListError(null);
    };

    return { code, left, pairings, layout, error, listError, switchError, setSwitchError, busy, refresh, pair, confirm, noMatch, disconnect, dismiss, allowViewing, turnedOff };
}

/** What `createAwayPanel` returns. */
export type AwayPanel = ReturnType<typeof createAwayPanel>;
