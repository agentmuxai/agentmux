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
export type TabSwitchCoverPhase = "hidden" | "covered" | "fading";

export interface TabSwitchCoverState {
    phase: TabSwitchCoverPhase;
    /**
     * The tab the switch is going to, while there is a cover. `null` while a tab is still being created: the new
     * tab has no id at the gesture, and it is activated later through `setActiveTab`, which re-arms this cover with
     * the real id (and with the settle wait the switch normally has).
     */
    target: string | null;
    /** Bumped on every switch, so a settled wait from an older one cannot lift a newer cover. */
    gen: number;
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

// Timers, not effects: this is module state that must survive the component that renders the cover, and a
// switch can begin before any workspace has mounted (a test host, a first switch during startup).
let capTimer: ReturnType<typeof setTimeout> | undefined;
let fadeTimer: ReturnType<typeof setTimeout> | undefined;

/**
 * The newest switch whose cover has painted. A cover that covers native panes does not paint until the host has cut
 * them, and the reveal must not start on a cover nobody has seen: an `opacity: 0` cover whose fade ran would leave
 * the tab uncovered only at its unmount. So a reveal that arrives first waits for the paint (task #50045).
 */
let paintedGen = 0;
let pendingReveal: number | null = null;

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
 */
export function beginTabSwitchCover(target: string | null): number {
    clearTimers();
    pendingReveal = null;
    const gen = state().gen + 1;
    setState({ phase: "covered", target, gen });
    capTimer = setTimeout(
        () => cappedReveal(gen),
        target == null ? TAB_SWITCH_COVER_CREATION_CAP_MS : TAB_SWITCH_COVER_CAP_MS
    );
    return gen;
}

/**
 * The cap: the store's own promise that a cover ends, whether or not it ever painted (no workspace mounted, or a
 * host that never answered the clip). A reveal that waited for a paint nobody will report must not keep the cover
 * state covered forever.
 */
function cappedReveal(gen: number): void {
    if (paintedGen !== gen) paintedGen = gen;
    revealTabSwitchCover(gen);
}

/**
 * The switch has landed: the destination is on screen and settled (or the cap ran out). Fades the cover out,
 * unless a newer switch has replaced this one — and once the cover has painted: a cover held back until the native
 * panes under it were cut is not revealed before it was ever seen (see `noteTabSwitchCoverPainted`).
 */
export function revealTabSwitchCover(gen: number): void {
    const current = state();
    if (current.gen !== gen || current.phase !== "covered") return;
    if (paintedGen !== gen) {
        pendingReveal = gen;
        return;
    }
    fadeOut(gen);
}

/** The cover is on screen: its last chance to start a reveal that arrived while it was held back. */
export function noteTabSwitchCoverPainted(gen: number): void {
    // A report from a switch that has been replaced (a component effect scheduled before the re-arm) must not mark the
    // newer cover: its own report comes, and a reveal waiting on the older one is dropped by the generation check.
    if (state().gen !== gen) return;
    paintedGen = gen;
    if (pendingReveal === gen) {
        pendingReveal = null;
        fadeOut(gen);
    }
}

function fadeOut(gen: number): void {
    const current = state();
    if (current.gen !== gen || current.phase !== "covered") return;
    clearTimers();
    setState({ ...current, phase: "fading" });
    fadeTimer = setTimeout(() => {
        const now = state();
        if (now.gen === gen && now.phase === "fading") setState({ phase: "hidden", target: null, gen: now.gen });
    }, TAB_SWITCH_COVER_FADE_MS + 40);
}

/** Whether the cover is over the tab content, so the browser panes under it must be hidden (freeze-frame). */
export function tabSwitchCoverHoldsPanes(): boolean {
    return state().phase !== "hidden";
}

/** Tests only: back to hidden, with no timer left to fire into another test. */
export function __resetTabSwitchCover(): void {
    clearTimers();
    paintedGen = 0;
    pendingReveal = null;
    setState(HIDDEN);
}
