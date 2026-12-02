// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A modal that leaves the page live (`lockPage={false}`) keeps the caret itself. With the page live nothing stops a
 * pane behind from taking focus (a field that focuses itself when something arrives), and `inert` no longer refuses
 * it. So focus that lands outside the modal goes back to where it was inside it, unless another dialog or a modal
 * above this one has it.
 */

import { isReachable, type StackEntry } from "./modal-stack";
import { firstFocusable } from "./modal-focus-trap";

export interface CaretGuardTargets {
    root: () => HTMLElement | undefined;
    panel: () => HTMLElement | undefined;
    entry: () => StackEntry | null;
}

/** Starts the guard. Returns what stops it, which answers null for the caller to keep in its place. */
export function holdCaret(t: CaretGuardTargets): () => null {
    const doc = t.root()?.ownerDocument ?? document;
    let inside: HTMLElement | null = null;
    const onFocusIn = (ev: FocusEvent): void => {
        const root = t.root();
        const entry = t.entry();
        const target = ev.target as Element | null;
        if (!target || !root) return;
        if (root.contains(target)) {
            inside = target as HTMLElement;
            return;
        }
        if (target.closest(".modal-root") || !entry || !isReachable(entry)) return;
        const panel = t.panel();
        const back = inside?.isConnected && root.contains(inside) ? inside : ((panel && firstFocusable(panel)) ?? panel);
        back?.focus({ preventScroll: true });
    };
    doc.addEventListener("focusin", onFocusIn, true);
    return () => {
        doc.removeEventListener("focusin", onFocusIn, true);
        return null;
    };
}
