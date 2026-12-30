// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Drive a monospace glyph from the shared ticker (shared-ticker.ts): follow the tick when motion is
 * allowed, stop under reduced motion or while `paused`, and redraw at once when the motion policy, `paused` or the
 * glyph's source changes.
 */

import { createEffect, on, onCleanup, untrack } from "solid-js";
import { shouldReduceMotion } from "@/app/motion/motion";
import { currentTick, subscribeFrames } from "./shared-ticker";

export function useTickerGlyph(
    el: () => HTMLSpanElement | undefined,
    glyph: (tick: number) => string,
    redrawOn?: () => unknown,
    paused?: () => boolean,
): void {
    const stopped = () => shouldReduceMotion("status") || !!paused?.();
    let stop: (() => void) | undefined;
    const follow = (on: boolean) => {
        stop?.();
        stop = on
            ? subscribeFrames((tick) => {
                  const target = el();
                  if (target) target.textContent = glyph(tick);
              })
            : undefined;
    };
    // Following starts here, not in an effect: an effect queued in a flush that throws never runs.
    follow(!untrack(stopped));
    createEffect(
        on(
            stopped,
            (now) => {
                follow(!now);
                const target = el();
                if (target) target.textContent = glyph(currentTick());
            },
            { defer: true }
        )
    );
    if (redrawOn) {
        createEffect(
            on(
                redrawOn,
                () => {
                    const target = el();
                    if (target) target.textContent = glyph(currentTick());
                },
                { defer: true }
            )
        );
    }
    onCleanup(() => stop?.());
}
