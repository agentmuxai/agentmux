// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Whether the window is being resized right now. A Browser pane's page is a native surface the host moves on a
// rectangle the page of this window sends it, so while the window is resized the page is placed a frame or more
// after the DOM around it, and for the length of a long frame (a layout of every pane: 100 to 370 ms in the host
// log) it is drawn where its pane no longer is. The browser view hides its page behind a still picture for as long
// as this is true, and shows it again once the final rect is placed (browser-view.tsx).

import { createSignal } from "solid-js";

/** How long the window must go without a resize event before the resize counts as over. */
export const RESIZE_QUIET_MS = 150;

const [resizing, setResizing] = createSignal(false);
let timer: ReturnType<typeof setTimeout> | undefined;
let watching = false;

function onResize(): void {
    setResizing(true);
    if (timer !== undefined) clearTimeout(timer);
    timer = setTimeout(() => {
        timer = undefined;
        setResizing(false);
    }, RESIZE_QUIET_MS);
}

/**
 * True from the first resize event of the window until `RESIZE_QUIET_MS` after the last. Reactive. The first
 * read starts listening, once for the window.
 */
export function windowResizing(): boolean {
    if (!watching && typeof window !== "undefined") {
        watching = true;
        window.addEventListener("resize", onResize);
    }
    return resizing();
}
