// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { type Attention, attentionLevel, onAttention } from "@/app/attention/attention";
import { type Accessor, createSignal, onCleanup } from "solid-js";

interface TickerEntry {
    tick: Accessor<number>;
    refCount: number;
    id: ReturnType<typeof setInterval> | undefined;
    /** The period `id` runs at, null when there is no timer. */
    period: number | null;
    stopAttention: () => void;
}

// One setInterval per distinct period. Ref-counted so the interval is cleared
// when the last subscriber unmounts.
const tickers = new Map<number, TickerEntry>();

/** A counter read while the window is only watched (visible, not in use) may step this slowly. */
export const WATCHING_MIN_TICK_MS = 2000;

/**
 * The period a tick of `ms` runs at while the window is at `at` (attention.ts): `ms` in use, no slower than
 * WATCHING_MIN_TICK_MS while watched, and none while hidden, when nobody can read it.
 */
export function tickPeriod(ms: number, at: Attention): number | null {
    if (at === "away") return null;
    return at === "watching" ? Math.max(ms, WATCHING_MIN_TICK_MS) : ms;
}

/**
 * Returns a reactive counter that increments every `ms` milliseconds.
 * All callers with the same period share one underlying setInterval.
 * Automatically cleans up when the last subscriber's reactive scope disposes.
 * The tick follows the window's attention: it slows while the window is only watched and stops while it is
 * hidden, then ticks once on the way back, so every reader catches up in one pass (no burst of missed ticks).
 *
 * Usage — always-on tick:
 *   const tick = useTick(1000);
 *   const now = createMemo(() => (tick(), Date.now()));
 *
 * Usage — gated via short-circuit (natural subscription pruning):
 *   const elapsed = createMemo(() => {
 *       const end = node.exitedAt ?? (tick(), Date.now());
 *       return formatElapsed(end - node.startedAt);
 *   });
 */
export function useTick(ms: number): Accessor<number> {
    let entry = tickers.get(ms);
    if (!entry) {
        const [tick, setTick] = createSignal(0);
        const bump = () => setTick((n) => n + 1);
        const created: TickerEntry = { tick, refCount: 0, id: undefined, period: null, stopAttention: () => {} };
        // A timer whose period does not change keeps running: restarting it on every focus change would push its
        // next tick back each time, and a minute counter would never tick for a person who switches windows often.
        const restart = () => {
            const period = tickPeriod(ms, attentionLevel());
            if (period === created.period) return;
            if (created.id !== undefined) clearInterval(created.id);
            created.period = period;
            created.id = period == null ? undefined : setInterval(bump, period);
        };
        restart();
        created.stopAttention = onAttention((next, prev) => {
            restart();
            if (prev === "away" && next !== "away") bump();
        });
        entry = created;
        tickers.set(ms, entry);
    }
    entry.refCount++;
    const captured = entry;
    onCleanup(() => {
        captured.refCount--;
        if (captured.refCount === 0) {
            if (captured.id !== undefined) clearInterval(captured.id);
            captured.stopAttention();
            tickers.delete(ms);
        }
    });
    return captured.tick;
}
