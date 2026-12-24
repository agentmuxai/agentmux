// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The window-tab switch cover: the theme's own background with the AgentMux mark, over the whole tab content,
 * from the click's own task until the destination tab has settled (task #49750).
 *
 * Why a cover at all: a window-tab switch is several frames of work — the pill, the swap, each pane's content
 * arriving (docs/analysis/ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §1). The person who clicked already
 * chose, so the answer to the click is a black cover with the mark in the very next frame, the switch finishes
 * behind it, and the cover fades out when the tab underneath has settled — so nothing is seen mid-swap and
 * nothing jumps after the reveal. It is the operator's own ask (2026-12-09): an instant black cover with the
 * logo, then a smooth reveal.
 *
 * The state is here; who paints it is `workspace/tab-switch-cover.tsx`, and who decides when it lifts is
 * `workspace.tsx` (the displayed tab plus its content settling). This module is deliberately dependency-free
 * (a state machine) so the browser pane's freeze-frame can read it without pulling the workspace in.
 */

import { createSignal } from "solid-js";

/** `hidden`: nothing on screen; `covered`: opaque, the switch is running underneath; `fading`: the reveal. */
type TabSwitchCoverPhase = "hidden" | "covered" | "fading";

interface TabSwitchCoverState {
    phase: TabSwitchCoverPhase;
    /**
     * The tab the switch is going to, while there is a cover. `null` while a tab is still being created: the new
     * tab has no id at the gesture, and it is activated later through `setActiveTab`, which re-arms this cover with
     * the real id (and with the settle wait the switch normally has).
     */
    target: string | null;
    /** Bumped on every switch, so a settled wait from an older one cannot lift a newer cover. */
    gen: number;
    /** The wait also lasts while a pane is covered because it is being shown again (`paneShowsHeld`). */
    waitShows?: boolean;
}

/** How long the cover takes to fade out once the destination has settled (the CSS uses this too). */
export const TAB_SWITCH_COVER_FADE_MS = 160;
/**
 * A tab that never settles is revealed anyway after this: a pane stuck loading must not hold the cover over a
 * person who has already chosen (requirement 6 of the task).
 */
export const TAB_SWITCH_COVER_CAP_MS = 1500;
/**
 * A NEW tab is built hidden before it is activated (tab-actions.ts `createTab`, whose preset can poll for up to
 * 2 s), so the cover that answers the gesture has to outlast a switch's cap. A hard stop, so a creation that never
 * finishes cannot keep the tab black.
 */
export const TAB_SWITCH_COVER_CREATION_CAP_MS = 4000;

const HIDDEN: TabSwitchCoverState = { phase: "hidden", target: null, gen: 0 };

const [state, setState] = createSignal<TabSwitchCoverState>(HIDDEN);
export { state as tabSwitchCover };

type PhaseListener = (phase: TabSwitchCoverPhase) => void;
const phaseListeners = new Set<PhaseListener>();

/** Watch phase changes without a component scope (schedulers holding work through the reveal, tests). */
function onTabSwitchCoverPhase(listener: PhaseListener): () => void {
    phaseListeners.add(listener);
    return () => phaseListeners.delete(listener);
}

function publish(next: TabSwitchCoverState): void {
    setState(next);
    for (const listener of [...phaseListeners]) listener(next.phase);
}

/** True while the cover is fading out: the reveal animation's frames. */
export function tabSwitchCoverFading(): boolean {
    return state().phase === "fading";
}

/**
 * Run `cb` once the cover is not fading (now, if it is not). Returns a cancel. The reveal lasts a fixed
 * 160 ms: work held for it runs after the cover has left the screen, never in an animation frame.
 */
export function whenTabSwitchCoverNotFading(cb: () => void): () => void {
    if (state().phase !== "fading") {
        cb();
        return () => {};
    }
    let cancelled = false;
    let off: (() => void) | undefined;
    off = onTabSwitchCoverPhase((phase) => {
        if (cancelled || phase === "fading") return;
        cancelled = true;
        off?.();
        cb();
    });
    return () => {
        if (cancelled) return;
        cancelled = true;
        off?.();
    };
}

// Timers, not effects: this is module state that must survive the component that renders the cover, and a
// switch can begin before any workspace has mounted (a test host, a first switch during startup).
let capTimer: ReturnType<typeof setTimeout> | undefined;
let fadeTimer: ReturnType<typeof setTimeout> | undefined;

function clearTimers(): void {
    if (capTimer !== undefined) {
        clearTimeout(capTimer);
        capTimer = undefined;
    }
    if (fadeTimer !== undefined) {
        clearTimeout(fadeTimer);
        fadeTimer = undefined;
    }
}

/**
 * A window-tab switch began. Call it in the click's own task, before the switch's work (tab-actions.ts
 * `setActiveTab` does), so the cover is painted in the next frame. A second switch while one is covered re-arms
 * the same cover for the new target rather than stacking a second one.
 *
 * `target` is `null` when a new tab's creation is what was clicked: the new tab has no id yet, and its activation
 * later re-arms the cover through `setActiveTab` (macOS look check, PR #9763: without this the cover popped in
 * ~100 ms after Cmd+T, once the tab was made and switched to).
 *
 * The end of a maximize uses the same cover over the tab already shown (layout/lib/layoutRestoreCover.ts), with
 * `waitShows`.
 */
export function beginTabSwitchCover(target: string | null, opts: { waitShows?: boolean } = {}): number {
    clearTimers();
    const gen = state().gen + 1;
    publish({ phase: "covered", target, gen, waitShows: opts.waitShows });
    capTimer = setTimeout(
        () => revealTabSwitchCover(gen),
        target == null ? TAB_SWITCH_COVER_CREATION_CAP_MS : TAB_SWITCH_COVER_CAP_MS
    );
    return gen;
}

/**
 * The switch has landed: the destination is on screen and settled (or the cap ran out). Fades the cover out,
 * unless a newer switch has replaced this one.
 */
export function revealTabSwitchCover(gen: number): void {
    const current = state();
    if (current.gen !== gen || current.phase !== "covered") return;
    clearTimers();
    publish({ ...current, phase: "fading" });
    fadeTimer = setTimeout(() => {
        const now = state();
        if (now.gen === gen && now.phase === "fading") publish({ phase: "hidden", target: null, gen: now.gen });
    }, TAB_SWITCH_COVER_FADE_MS + 40);
}

/** Whether the cover is over the tab content, so the browser panes under it must be hidden (freeze-frame). */
export function tabSwitchCoverHoldsPanes(): boolean {
    return state().phase !== "hidden";
}

/** Tests only: back to hidden, with no timer left to fire into another test. */
export function __resetTabSwitchCover(): void {
    clearTimers();
    publish(HIDDEN);
}
