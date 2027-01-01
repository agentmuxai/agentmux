// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The window opacities AgentMux offers: the logo menu, the version panel's slider and Settings all read this list, so
 * they stop at the same places. Finer at the top, and nothing below the last one is offered or shown.
 */

/** Least opaque first, which is the order a slider takes them in. */
export const OPACITY_STEPS: readonly number[] = [0.5, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8, 0.85, 0.9, 0.92, 0.94, 0.96, 0.98, 1];

export const OPACITY_MIN = OPACITY_STEPS[0];

/** A value saved or written from outside the list's range is shown at the nearest end of it. */
export function clampOpacity(value: number): number {
    return Math.max(OPACITY_MIN, Math.min(1, value));
}

/** The step nearest `value`, the more opaque of two equally near (0.97 is 0.98). */
export function nearestStep(value: number, steps: readonly number[] = OPACITY_STEPS): number {
    // Whole percents: 0.98 - 0.97 and 0.97 - 0.96 are not the same number in floating point.
    const away = (step: number) => Math.abs(Math.round(step * 100) - Math.round(value * 100));
    return steps.reduce((best, step) => (away(step) <= away(best) ? step : best));
}
