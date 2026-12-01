// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a window-tab drag and a pane-tab drag both do around the drag itself: suppress the browser's snap-back of
 * the drag picture, and hear Escape. One copy, so a platform branch added to one kind of tab reaches the other.
 */

import { preventUnhandled } from "@atlaskit/pragmatic-drag-and-drop/prevent-unhandled";
import { isWindows } from "@/util/platformutil";
import { markEscaped } from "./drag-session";

/**
 * The snap-back of the drag picture after a release outside every drop target, which is what a tear-off is: on
 * macOS and Linux the browser animates the picture back into the window first. Suppressed for the drag there
 * (the same as whole-pane drags, TileLayout.darwin.tsx and TileLayout.linux.tsx). Left alone on Windows, whose
 * tear-off relies on the release staying unhandled.
 */
export const snapBack = {
    suppress(): void {
        if (!isWindows()) preventUnhandled.start();
    },
    restore(): void {
        if (!isWindows()) preventUnhandled.stop();
    },
};

/**
 * Mark the drag session escaped when Escape is pressed, until the returned function is called. An HTML5 drag
 * does not end on Escape and has no API to end it, but the page still gets its key events, so the key is
 * recorded on the session and the release reads it there: an escaped drag neither tears off nor reorders.
 * `during`: the key counts only while this holds (a listener that outlives its drag).
 */
export function markEscapeDuringDrag(during: () => boolean = () => true): () => void {
    const onKey = (e: KeyboardEvent) => {
        if (e.key === "Escape" && during()) markEscaped();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
}
