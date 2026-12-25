// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A field that records shortcuts (the recorder, search by key): while one has the focus the global keys are off, so a
// bound key is recorded instead of run, and the field gets every press in the capture phase, before anything else.
// Only while focused: a recorder left open must not turn off the window's shortcuts.

import { onCleanup, onMount } from "solid-js";

import { disableGlobalKeybindings, enableGlobalKeybindings } from "@/app/store/keymodel";

/** The capture fields on screen. */
const fields = new Set<EventTarget>();
/** `disableGlobalKeybindings` is one switch: whether a capture field holds it. */
let off = false;

function setOff(next: boolean): void {
    if (next === off) return;
    off = next;
    if (next) disableGlobalKeybindings();
    else enableGlobalKeybindings();
}

/** Wires `onKey` to `field`'s presses, takes the focus, and keeps the global keys off while the field has it. */
export function useKeyCapture(field: () => HTMLInputElement | undefined, onKey: (e: KeyboardEvent) => void): void {
    const hold = () => setOff(true);
    // Focus moving to another capture field keeps them off.
    const letGo = (e: FocusEvent) => {
        if (!e.relatedTarget || !fields.has(e.relatedTarget)) setOff(false);
    };
    onMount(() => {
        const el = field();
        if (!el) return;
        fields.add(el);
        el.addEventListener("keydown", onKey, true);
        el.addEventListener("focus", hold);
        el.addEventListener("blur", letGo);
        el.focus();
        onCleanup(() => {
            el.removeEventListener("keydown", onKey, true);
            el.removeEventListener("focus", hold);
            el.removeEventListener("blur", letGo);
            fields.delete(el);
            // A field removed while focused may get no blur.
            if (!document.activeElement || !fields.has(document.activeElement)) setOff(false);
        });
    });
}
