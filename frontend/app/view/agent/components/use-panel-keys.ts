// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, onCleanup } from "solid-js";
import { eventBelongsToPaneOf, isEditableTarget } from "@/util/focusutil";

/** An input method is using the key (Enter takes its suggestion, Escape drops it), so it is not for us. Safari's
 *  synthetic keydown has `keyCode` 229 and no `isComposing`; both checks are needed. */
export const isComposingKey = (e: KeyboardEvent): boolean => e.isComposing || e.keyCode === 229;

export interface PanelKeyContext {
    /** The key came from inside the panel itself. */
    inPanel: boolean;
    /** The key came from somewhere the user types (composer, search, a field). */
    editable: boolean;
}

/**
 * The key plumbing the decision and question panels share, installed while
 * `active()` is true:
 * - a capture-phase `window` keydown listener, because the panel is
 *   `tabindex=-1` and never focused, so a listener on it would never fire
 *   (#556);
 * - scoped to this panel's pane, so a prompt in pane A ignores keys typed in
 *   pane B (`eventBelongsToPaneOf`);
 * - `onKey` gets whether the key came from inside the panel and from an
 *   editable target, which every Enter/Escape rule depends on.
 *
 * `onFocusIn`, if given, gets `focusin` events that land inside the panel
 * (Tab into it fires keydown on the element focus is leaving, #2787).
 */
export function usePanelKeys(
    root: () => HTMLElement | undefined,
    active: () => boolean,
    onKey: (e: KeyboardEvent, ctx: PanelKeyContext) => void,
    onFocusIn?: (e: FocusEvent) => void
): void {
    const contains = (target: EventTarget | null) => {
        const el = root();
        return !!el && !!target && el.contains(target as Node);
    };
    createEffect(() => {
        if (!active()) return;
        const handleKey = (e: KeyboardEvent) => {
            if (!eventBelongsToPaneOf(e, root())) return;
            onKey(e, { inPanel: contains(e.target), editable: isEditableTarget(e.target) });
        };
        const handleFocusIn = (e: FocusEvent) => {
            if (contains(e.target)) onFocusIn?.(e);
        };
        window.addEventListener("keydown", handleKey, true);
        // `focusin` bubbles to `window`; no capture needed.
        if (onFocusIn) window.addEventListener("focusin", handleFocusIn);
        onCleanup(() => {
            window.removeEventListener("keydown", handleKey, true);
            if (onFocusIn) window.removeEventListener("focusin", handleFocusIn);
        });
    });
}
