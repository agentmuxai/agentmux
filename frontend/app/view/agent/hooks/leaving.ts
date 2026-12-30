// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether the person has moved on from an Up or a Next that is waiting for messages to load: they type, scroll, or press in
 * the transcript. Listened for only while there is something to call off.
 */

/** Wheel and touch events closer together than this are one gesture. */
const GESTURE_GAP_MS = 150;

const MOVING_KEYS = new Set(["PageUp", "PageDown", "Home", "End", "ArrowUp", "ArrowDown", " ", "Enter", "Escape"]);

/** Calls `onLeave` each time the person does something else in `root`. Returns the way to stop listening. */
export function watchForLeaving(root: HTMLElement, onLeave: () => void): () => void {
    let lastMove = performance.now();
    // The rest of a scroll that was running at the press (a trackpad goes on by itself) is not a move away.
    const onMove = (): void => {
        const now = performance.now();
        const sameGesture = now - lastMove < GESTURE_GAP_MS;
        lastMove = now;
        if (!sameGesture) onLeave();
    };
    const within = (e: Event, selector: string): boolean => e.target instanceof Element && !!e.target.closest(selector);
    const onPointerDown = (e: Event): void => {
        if (within(e, ".agent-document")) onLeave();
    };
    const onKey = (e: KeyboardEvent): void => {
        // The jump's own keys (Alt), its buttons', and every other shortcut are not a move away.
        if (e.altKey || e.ctrlKey || e.metaKey || !MOVING_KEYS.has(e.key) || within(e, ".agent-jump-last-message, .agent-jump-next-message")) return;
        onLeave();
    };
    const listeners: [string, EventListener][] = [
        ["wheel", onMove],
        ["touchmove", onMove],
        ["pointerdown", onPointerDown],
        ["keydown", onKey as EventListener],
        ["input", onLeave],
    ];
    for (const [type, fn] of listeners) root.addEventListener(type, fn, { capture: true, passive: true });
    return () => {
        for (const [type, fn] of listeners) root.removeEventListener(type, fn, { capture: true });
    };
}
