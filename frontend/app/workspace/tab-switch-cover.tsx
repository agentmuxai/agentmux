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
 *
 * The cover paints only once the host has the cut: a pane that is over the tab content draws over the DOM, so a
 * cover painted in the same frame as the clip would have the page over it until the host applied the clip and the
 * compositor took it (task #50045). With no native pane under the cover there is nothing to wait for and it paints
 * in the click's frame. A cover that never got the word paints anyway after `COVER_HOLD_CAP_MS`, so a slow host
 * delays the click's answer rather than swallowing it.
 */

import { BrainSpinner } from "@/app/element/BrainSpinner";
import {
    flushPaneOverlayClipNow,
    overlayMeetsPane,
    overlayMeetsShownPane,
    registerPaneOverlay,
    type PaneOverlayHandle,
} from "@/app/platform/pane-overlay";
import { createEffect, createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import {
    noteTabSwitchCoverPainted,
    TAB_SWITCH_COVER_FADE_MS,
    tabSwitchCover,
} from "@/app/store/tab-switch-cover";
import "./tab-switch-cover.scss";

/**
 * The longest the cover waits, once the clip is sent, for the panes under it to be hidden and the compositor to take
 * that: two frames (about 33 ms) in the normal case. Past it the cover is painted anyway, so a host that does not
 * answer cannot swallow the click.
 */
export const COVER_HOLD_CAP_MS = 100;

/** The cover itself: mounted only while a switch is covered or fading, so its pane-overlay registration goes with it. */
function CoverSurface(props: { fading: boolean }): JSX.Element {
    let el: HTMLDivElement | undefined;
    let overlay: PaneOverlayHandle | undefined;
    // Whether the cover may paint: false until the panes it covers are cut (or there are none, or the cap ran out).
    const [shown, setShown] = createSignal(false);
    onMount(() => {
        if (!el) return;
        overlay = registerPaneOverlay(el);
        // The click's own task, not the frame boundary: the host has to cut a native pane before this frame paints,
        // or the page that was on screen draws over the cover for a frame.
        const clip = flushPaneOverlayClipNow();
        const show = () => setShown(true);
        if (!overlayMeetsPane(el)) {
            // Nothing native under it in this window: the click's own frame is the answer, as before.
            show();
            return;
        }
        // A pane already over the tab needs the host's cut AND the compositor to take it (two frames). One that is
        // only about to be shown (another tab's) is placed after the answer, and the host cuts it then: the answer
        // is enough. The host's answer means the clip is applied, not just sent.
        const onScreen = overlayMeetsShownPane(el);
        const timer = setTimeout(show, COVER_HOLD_CAP_MS);
        void clip.then(() => {
            if (!onScreen) {
                show();
                return;
            }
            requestAnimationFrame(() => requestAnimationFrame(show));
        });
        onCleanup(() => clearTimeout(timer));
    });
    onCleanup(() => overlay?.release());
    // The store holds a reveal that arrives before the cover painted (it would fade a cover nobody saw). Reported per
    // generation, since a newer switch re-arms this same element.
    createEffect(() => {
        const gen = tabSwitchCover().gen;
        if (shown()) noteTabSwitchCoverPainted(gen);
    });
    return (
        <div
            ref={(e) => (el = e)}
            class={`tab-switch-cover${props.fading && shown() ? " is-fading" : ""}${shown() ? "" : " is-held"}`}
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
