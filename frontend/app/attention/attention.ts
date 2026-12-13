// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Is anyone looking? One answer for every clock, animation and poll that only matters to a person watching.
 *
 * Spinners, one-second counters, the Atlas and the status bar redraw on timers and on every store change, and most
 * of that time the window is not the one in use. Each of them used to decide for itself, or not at all. They ask here.
 *
 *   active    the user is in this window (page focused, or one of its browser panes has the keys) and it is visible.
 *             Everything runs as before.
 *   watching  visible but not the window in use: another window or app has the keys. The window may still be
 *             read on a second screen, so what it shows stays correct and moving, only at a lower rate
 *             (WATCHING_SLOWDOWN). The page cannot tell this from a window another one covers: the platform
 *             does not report occlusion everywhere.
 *   away      the page is hidden (minimized, or covered where the platform reports it). Nothing can be seen:
 *             animations and tickers stop, and run once on the way back so the first thing seen is current.
 *
 * A clock restarts itself on a change (`onAttention`); it does not poll. Anything the person must see live
 * (an agent asking for input, a notification) is state, not animation: it does not depend on a clock, so it is
 * not gated here. Gate only what redraws on a timer.
 */

import { onInputOwnerChange, userInThisWindow } from "@/app/store/input-owner";
import { createMemo, createSignal, type Accessor } from "solid-js";

export type Attention = "active" | "watching" | "away";

/** How many times slower a clock that follows `attentionPeriod` runs while the window is watched, not used. */
export const WATCHING_SLOWDOWN = 4;

function compute(): Attention {
    if (typeof document === "undefined" || typeof window === "undefined") return "active";
    if (document.visibilityState === "hidden") return "away";
    return userInThisWindow() ? "active" : "watching";
}

/**
 * Where the page starts, before any focus or visibility event: hidden or in use. `document.hasFocus()` is not read
 * here: a page that has not been told it lost focus is taken to have it, so a window the host never reports on only
 * keeps running at full pace (the cost is some work, never a stale or frozen view). The first event settles it.
 */
function initial(): Attention {
    if (typeof document === "undefined") return "active";
    return document.visibilityState === "hidden" ? "away" : "active";
}

let level: Attention = initial();
let wired = false;
const listeners = new Set<(next: Attention, prev: Attention) => void>();
const [signal, setSignal] = createSignal<Attention>(level);

function update(): void {
    const next = compute();
    if (next === level) return;
    const prev = level;
    level = next;
    setSignal(next);
    // One line a change, so a perf log says when the window was in use, watched or hidden, and what the page itself
    // reported (visibility and focus): whether a covered window is ever reported hidden is read from these.
    console.info(`[perf] attention ${prev}>${next} visibility=${document.visibilityState} focus=${document.hasFocus()}`);
    for (const listener of [...listeners]) {
        try {
            listener(next, prev);
        } catch (e) {
            console.error("[attention] a listener failed", e);
        }
    }
}

function wire(): void {
    if (wired || typeof window === "undefined" || typeof document === "undefined") return;
    wired = true;
    window.addEventListener("focus", update);
    window.addEventListener("blur", update);
    document.addEventListener("visibilitychange", update);
    // A browser pane taking or giving up the keyboard fires neither focus nor blur.
    onInputOwnerChange(update);
    level = initial();
    setSignal(level);
}

/** The level now. Not reactive: for a clock's own decisions. */
export function attentionLevel(): Attention {
    wire();
    return level;
}

/** The level, reactive. */
export function useAttention(): Accessor<Attention> {
    wire();
    return signal;
}

/**
 * Call `listener(next, prev)` whenever the level changes. Returns the unsubscribe. A listener that throws is
 * logged and the others still run.
 */
export function onAttention(listener: (next: Attention, prev: Attention) => void): () => void {
    wire();
    listeners.add(listener);
    return () => {
        listeners.delete(listener);
    };
}

/**
 * The period a clock that wants `ms` should run at now: `ms` while active, slower while watched, and `null`
 * (no timer at all) while away.
 */
export function attentionPeriod(ms: number, at: Attention = attentionLevel()): number | null {
    if (at === "away") return null;
    return at === "watching" ? ms * WATCHING_SLOWDOWN : ms;
}

/** Test seam: recompute from the document now (a test that changes visibility or focus calls it). */
export function refreshAttention(): void {
    update();
}

/**
 * A memo that stops following its sources while the window is hidden, and reads them afresh the moment it is not:
 * a view fed through it does no work (no recompute, no DOM write, no layout) for a window nobody can see, and shows
 * the current state, in one pass, when the window comes back. Its sources are not read while away, so a change to
 * them queues nothing. The first value is always computed, even if the window starts out hidden.
 *
 * Only for what redraws as a result of change and is read for looking at. State that something else acts on (an
 * agent's request for input, a notification) must not go through it.
 */
export function attentionMemo<T>(fn: () => T, options?: { equals?: false | ((prev: T, next: T) => boolean) }): Accessor<T> {
    const level = useAttention();
    let have = false;
    let last: T;
    return createMemo(() => {
        const away = level() === "away";
        if (have && away) return last;
        last = fn();
        have = true;
        return last;
    }, undefined, options);
}
