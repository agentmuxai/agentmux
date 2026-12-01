// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Watches one HTML5 drag for its pointer leaving the window and coming back. A `dragleave` to nowhere is the
 * pointer leaving the window, as pragmatic-dnd reads it; a `dragenter` from nowhere is it coming back. A
 * `dragend` with no drop effect may be Escape: `cancelled` runs when it was. The watch ends with its own
 * `dragend`, since the source's release comes first, or when the returned function is called; `stopped` runs
 * either way, after the listeners are gone.
 */

import { endedByEscape } from "./native-cancel";

export interface WindowExitHandlers {
    left: () => void;
    entered: () => void;
    cancelled: () => void;
    stopped?: () => void;
}

export function watchDragWindowExit(on: WindowExitHandlers): () => void {
    if (typeof document === "undefined") return () => {};
    const left = (e: DragEvent) => {
        if (e.relatedTarget === null) on.left();
    };
    const entered = (e: DragEvent) => {
        if (e.relatedTarget === null) on.entered();
    };
    const ended = (e: DragEvent) => {
        stop();
        if (e.dataTransfer?.dropEffect !== "none") return;
        void endedByEscape("none").then((cancelled) => {
            if (cancelled) on.cancelled();
        });
    };
    const stop = () => {
        document.removeEventListener("dragleave", left);
        document.removeEventListener("dragenter", entered);
        document.removeEventListener("dragend", ended);
        on.stopped?.();
    };
    document.addEventListener("dragleave", left);
    document.addEventListener("dragenter", entered);
    document.addEventListener("dragend", ended);
    return stop;
}
