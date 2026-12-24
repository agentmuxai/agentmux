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
import { createSignal, onCleanup } from "solid-js";

/** The setting that turns AgentMux Away on for this computer. Absent means off. */
export const AWAY_SETTING = "away:allow";

/** How often the list is read while a code is showing, so a browser that just paired appears without a click. */
export const WATCH_MS = 4000;

/** How often the list is read while the panel shows a live pairing and no code is showing: slower than for a code. */
export const WAITING_MS = 10000;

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

/** The slower read while some pairing is live: `sync` starts it when one is and ends it when none is; `stop` ends it. */
function createWaitingWatch(read: () => Promise<void>, anyWaiting: () => boolean) {
    let timer: ReturnType<typeof setInterval> | undefined;
    const stop = () => {
        if (timer !== undefined) clearInterval(timer);
        timer = undefined;
    };
    const sync = () => {
        if (!anyWaiting()) return stop();
        if (timer === undefined) timer = setInterval(() => void read(), WAITING_MS);
    };
    return { sync, stop };
}

/** The code on screen: its countdown, the reading that goes on while it is good, and when it leaves. */
function createShownCode(now: () => number) {
    const [code, setCode] = createSignal<AwayCode | null>(null);
    // Milliseconds left on the code on screen; ticks each second.
    const [left, setLeft] = createSignal(0);
    let tick: ReturnType<typeof setInterval> | undefined;
    let expiry: ReturnType<typeof setTimeout> | undefined;
    let watch: ReturnType<typeof setInterval> | undefined;
    // The browsers listed when the code was made; null when no list had been read yet.
    let listedBefore: Set<string> | null = null;

    const stopTimers = () => {
        if (expiry !== undefined) clearTimeout(expiry);
        if (watch !== undefined) clearInterval(watch);
        if (tick !== undefined) clearInterval(tick);
        expiry = watch = tick = undefined;
    };

    /** Drops the code from the screen: its time is up, or AgentMux Away was turned off. */
    const clear = () => {
        stopTimers();
        setCode(null);
    };

    /** Shows `next` until its time is up, reading the list with `read` meanwhile. `before` is what was listed when it was made. */
    const show = (next: AwayCode, before: AwayPairingInfo[] | null, read: () => void) => {
        stopTimers();
        listedBefore = before && new Set(before.map((p) => p.pairing_id));
        setCode(next);
        setLeft(Math.max(0, next.expiresAt - now()));
        tick = setInterval(() => setLeft(Math.max(0, next.expiresAt - now())), 1000);
        expiry = setTimeout(() => {
            clear();
            read();
        }, Math.max(0, next.expiresAt - now()));
        watch = setInterval(read, WATCH_MS);
    };

    /**
     * A browser listed that was not there when the code was made has used the code, which works once: it leaves the screen.
     * The list is still read as often until the code's time would have been up, for the check code to appear.
     */
    const dropIfUsed = (listed: AwayPairingInfo[]) => {
        if (!code()) return;
        if (listedBefore === null) {
            listedBefore = new Set(listed.map((p) => p.pairing_id));
        } else if (listed.some((p) => !listedBefore!.has(p.pairing_id))) {
            if (tick !== undefined) clearInterval(tick);
            tick = undefined;
            setCode(null);
        }
    };

    return { code, left, show, clear, stopTimers, dropIfUsed };
}

/** The person's gestures on a pairing. Each is the call, its refusal shown if there is one, then the list read again. */
function createGestures(setError: (text: string | null) => void, refresh: () => Promise<void>) {
    const act = async (call: () => Promise<unknown>): Promise<void> => {
        setError(null);
        try {
            await call();
        } catch (e) {
            setError(refusalText(e));
        }
        await refresh();
    };

    /** "Disconnect": ends one pairing. `mismatch` says the codes did not match, which srv logs as such. */
    const disconnect = (pairingId: string, mismatch?: boolean) =>
        act(() => RpcApi.AwayRevokeCommand(TabRpcClient, mismatch ? { pairing_id: pairingId, mismatch } : { pairing_id: pairingId }));

    /** "It matches": the person compared the check codes. srv works the code out again from the cloud's list before it confirms. */
    const confirm = (pairingId: string, shown: string) => act(() => RpcApi.AwayConfirmCommand(TabRpcClient, { pairing_id: pairingId, code: shown }));

    /** "It doesn't match": the codes differ, so this pairing is ended for good (srv logs it as a possible interception). */
    const noMatch = (pairingId: string) => disconnect(pairingId, true);

    /** "Allow viewing": lets a browser whose viewing the person stopped watch again. */
    const allowViewing = (deviceId: string) => act(() => RpcApi.ViewerStopWatchingCommand(TabRpcClient, { device_id: deviceId, resume: true }));

    return { disconnect, confirm, noMatch, allowViewing };
}

/** The block's state. Call it once inside the component: its timers end with the component. */
export function createAwayPanel(allowed: () => boolean, now: () => number = Date.now) {
    const onScreen = createShownCode(now);
    const [pairings, setPairings] = createSignal<AwayPairingInfo[]>([]);
    const [error, setError] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);
    // The slower read while a pairing is live, apart from the code's own timers, so a new code does not end it. Confirmed ones
    // count too: the browser can end its pairing, and the list should stop showing it.
    const waiting = createWaitingWatch(
        () => refresh(),
        () => allowed() && pairings().some((p) => !p.revoked && !p.ended_here),
    );
    // Bumped when AgentMux Away is turned off or the block goes away: an answer that comes after that is dropped.
    let generation = 0;
    onCleanup(() => {
        generation++;
        onScreen.stopTimers();
        waiting.stop();
    });

    // Reads of the list, numbered as they are asked: an answer older than the one on screen is dropped, so a slow read from
    // before a Disconnect cannot put the browser back.
    let asked = 0;
    let shown = 0;

    /** Reads the browsers paired from this computer. A failure is shown while the setting is on; the list stays as it was. */
    const refresh = async (): Promise<void> => {
        const started = generation;
        const mine = ++asked;
        // Also dropped: an answer that comes after the setting was turned off or the block went away.
        const stale = () => started !== generation || mine < shown;
        try {
            const out = await RpcApi.AwayPairingsCommand(TabRpcClient);
            if (stale()) return;
            shown = mine;
            const listed = out.pairings.filter((p) => !p.revoked);
            setPairings(listed);
            onScreen.dropIfUsed(listed);
            waiting.sync();
        } catch (e) {
            if (!stale() && allowed()) setError(refusalText(e));
        }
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
            onScreen.show({ code: out.code, expiresAt: out.expires_at }, shown > 0 ? pairings() : null, () => void refresh());
        } catch (e) {
            if (started === generation) setError(refusalText(e));
        } finally {
            setBusy(false);
        }
    };

    const { disconnect, confirm, noMatch, allowViewing } = createGestures(setError, refresh);

    /** AgentMux Away is off: no code and no polling. The paired browsers stay listed, to be disconnected. */
    const turnedOff = () => {
        generation++;
        onScreen.clear();
        waiting.stop();
        setError(null);
    };

    return { code: onScreen.code, left: onScreen.left, pairings, error, busy, refresh, pair, confirm, noMatch, disconnect, allowViewing, turnedOff, setError };
}

/** What `createAwayPanel` returns. */
export type AwayPanel = ReturnType<typeof createAwayPanel>;
