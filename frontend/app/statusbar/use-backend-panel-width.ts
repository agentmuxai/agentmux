// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createSignal, onCleanup, onMount, type Accessor } from "solid-js";
import { chromeZoomAtom } from "@/app/store/chrome-zoom";
import { backendPanelWidth } from "./backend-panel-width";

/**
 * The backend status panel's width, following the window and the chrome zoom
 * while the panel is open. backend-panel-width.ts says what that width is and
 * why; the body is zoomed, so its width is in those same zoomed pixels.
 */
export function useBackendPanelWidth(): Accessor<number> {
    const fit = () => backendPanelWidth(chromeZoomAtom(), window.innerWidth);
    const [width, setWidth] = createSignal(fit());
    onMount(() => {
        const onResize = () => setWidth(fit());
        window.addEventListener("resize", onResize);
        onCleanup(() => window.removeEventListener("resize", onResize));
    });
    // A chrome-zoom change rescales the body, so the width it fits into changes too.
    createEffect(() => setWidth(fit()));
    return width;
}
