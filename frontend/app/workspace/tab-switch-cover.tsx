// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The cover over a window's tab content while a switch settles: the theme's own background with the AgentMux
 * mark, up in the click's frame and gone once the destination tab has settled (task #49750; the state is in
 * store/tab-switch-cover.ts, the settle wait in workspace.tsx).
 *
 * A native browser pane sits above the DOM at the window level, so it would draw over this cover. The cover
 * therefore registers itself as a pane overlay (`registerPaneOverlay`, the same mechanism a menu over a browser
 * pane uses): the host cuts the pane around this box, or hides it whole. The `data-pane-overlay` attribute stays
 * for the Windows auto-discovery service (and for `isRegisteredPaneOverlay`), but it is not enough on macOS or
 * Linux — that service only runs on Windows — which is why the registration is explicit.
 */

import { BrainSpinner } from "@/app/element/BrainSpinner";
import { flushPaneOverlayClipNow, registerPaneOverlay, type PaneOverlayHandle } from "@/app/platform/pane-overlay";
import { onCleanup, onMount, Show, type JSX } from "solid-js";
import { TAB_SWITCH_COVER_FADE_MS, tabSwitchCover } from "@/app/store/tab-switch-cover";
import "./tab-switch-cover.scss";

/** The cover itself: mounted only while a switch is covered or fading, so its pane-overlay registration goes with it. */
function CoverSurface(props: { fading: boolean }): JSX.Element {
    let el: HTMLDivElement | undefined;
    let overlay: PaneOverlayHandle | undefined;
    onMount(() => {
        if (!el) return;
        overlay = registerPaneOverlay(el);
        // The click's own task, not the frame boundary: the host has to cut a native pane before this frame paints,
        // or the page that was on screen draws over the cover for one frame.
        flushPaneOverlayClipNow();
    });
    onCleanup(() => overlay?.release());
    return (
        <div
            ref={(e) => (el = e)}
            class={`tab-switch-cover${props.fading ? " is-fading" : ""}`}
            data-pane-overlay
            aria-hidden="true"
            // One duration for the state machine and the fade: the store decides when the fade is over.
            style={{ "transition-duration": `${TAB_SWITCH_COVER_FADE_MS}ms` }}
        >
            <BrainSpinner flip />
        </div>
    );
}

export function TabSwitchCover(): JSX.Element {
    const cover = tabSwitchCover;
    return (
        <Show when={cover().phase !== "hidden"}>
            <CoverSurface fading={cover().phase === "fading"} />
        </Show>
    );
}
