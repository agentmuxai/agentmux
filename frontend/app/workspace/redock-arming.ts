// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Redock state: which window a floater is over, shared by the two sides of a redock.
 *
 * The floater and the window under it each run this over the SAME hover event stream, so both agree on the
 * window the drag is over. There is no dwell and no speed gate: a window the floater is over shows its landing
 * guides at once, and the drag docks only where the pointer is on one of them (redock-ghost.ts holds the
 * target the guide shows; a release over no guide leaves the pane floating, floating-pane-workspace.tsx).
 *
 * The module never reads a clock.
 */

export interface RedockHoverSample {
    /** Resolved redock target window label, or null when over nothing dockable. */
    target: string | null;
    /** Cursor position in CSS px, and a monotonic timestamp in ms. Kept for callers; the state does not use them. */
    x?: number;
    y?: number;
    t?: number;
}

export interface RedockArmingOutcome {
    /** Whether the floater is over a window that can take it. */
    armed: boolean;
    /** True when this sample took away a window that was showing the landing guides. */
    clearIndicator: boolean;
}

export interface RedockArming {
    sample(s: RedockHoverSample): RedockArmingOutcome;
    /**
     * Whether the last sample was over a window. Deliberately only what a sample confirmed, never extrapolated:
     * a release must not dock into a window the pointer has since left (codex P1 on #3124).
     */
    isArmed(): boolean;
    /** Current resolved target, for pre-capturing the drop before teardown. */
    target(): string | null;
    reset(): void;
}

export function createRedockArming(): RedockArming {
    let target: string | null = null;
    return {
        sample(s: RedockHoverSample): RedockArmingOutcome {
            const wasArmed = target !== null;
            target = s.target;
            return { armed: target !== null, clearIndicator: wasArmed && target === null };
        },

        isArmed(): boolean {
            return target !== null;
        },

        target(): string | null {
            return target;
        },

        reset(): void {
            target = null;
        },
    };
}
