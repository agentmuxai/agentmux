// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A toast that closes itself and says when: "Toast closes in 7s", the seconds and nothing else (no bar). One timer per
 * toast, ticking once a second, no layout read. The countdown holds while the pointer or the keyboard focus is on the
 * toast and starts again from the top when both have left it, so a toast being read never closes.
 */

import { t } from "@/app/i18n/i18n";
import { createSignal, onCleanup, type JSX } from "solid-js";

export type ToastCountdown = {
    /** Whole seconds left. */
    seconds: () => number;
    held: () => boolean;
    /** The pointer or focus is on the toast (true) or has left it (false). */
    hold: (held: boolean) => void;
};

/** `ms` is the countdown's length (absent or 0: none, and nothing runs); `onDone` runs once, at the end. */
export function useToastCountdown(ms: number | undefined, onDone: () => void): ToastCountdown {
    const total = ms && ms > 0 ? Math.ceil(ms / 1000) : 0;
    const [seconds, setSeconds] = createSignal(total);
    const [held, setHeld] = createSignal(false);
    let timer: ReturnType<typeof setInterval> | undefined;
    const stop = () => {
        if (timer !== undefined) clearInterval(timer);
        timer = undefined;
    };
    const tick = () => {
        const left = seconds() - 1;
        setSeconds(left);
        if (left <= 0) {
            stop();
            onDone();
        }
    };
    const start = () => {
        stop();
        setSeconds(total);
        timer = setInterval(tick, 1000);
    };
    if (total > 0) start();
    onCleanup(stop);
    return {
        seconds,
        held,
        hold: (h) => {
            if (total === 0 || h === held()) return;
            setHeld(h);
            if (h) stop();
            else start();
        },
    };
}

/**
 * What a toast does with the pointer, focus and keys: hovering and keyboard focus each hold it (the expiry's pause, and
 * the countdown) and it resumes only when neither does; Esc closes a toast that counts down, at once, from any button in it.
 */
export function useToastHold(opts: {
    countdownMs: number | undefined;
    onRemove: () => void;
    onHold?: () => void;
    onRelease?: () => void;
}) {
    const countdown = useToastCountdown(opts.countdownMs, opts.onRemove);
    let hovering = false;
    let focused = false;
    const sync = () => {
        const held = hovering || focused;
        countdown.hold(held);
        if (held) opts.onHold?.();
        else opts.onRelease?.();
    };
    return {
        countdown,
        hoverIn: () => {
            hovering = true;
            sync();
        },
        hoverOut: () => {
            hovering = false;
            sync();
        },
        focusIn: () => {
            focused = true;
            sync();
        },
        focusOut: (e: FocusEvent & { currentTarget: HTMLElement }) => {
            // Focus moving between this toast's own buttons is still focus inside it.
            if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
            focused = false;
            sync();
        },
        keyDown: (e: KeyboardEvent) => {
            if (e.key !== "Escape" || !opts.countdownMs) return;
            e.stopPropagation();
            opts.onRemove();
        },
    };
}

/** "Toast closes in 7s". */
export function ToastCountdownLine(props: { countdown: ToastCountdown }): JSX.Element {
    return (
        <div class="toast-countdown" data-testid="toast-countdown">
            <div class="toast-countdown-text">{t("toast.countdown", { seconds: props.countdown.seconds() })}</div>
        </div>
    );
}
