// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The cover over a window's tab content while a switch settles: the theme's own background with the AgentMux
 * mark, up in the click's frame and gone once the destination tab has settled (task #49750; the state is in
 * store/tab-switch-cover.ts, the settle wait in workspace.tsx).
 *
 * `data-pane-overlay` is what keeps a browser pane from showing through: native browser panes sit above the DOM
 * at the window level, so the host cuts the pane around this box (or hides it whole), and the pane's own
 * freeze-frame carries its content into the reveal (view/browser/use-freeze-frame.ts).
 */

import { BrainSpinner } from "@/app/element/BrainSpinner";
import { Show, type JSX } from "solid-js";
import { TAB_SWITCH_COVER_FADE_MS, tabSwitchCover } from "@/app/store/tab-switch-cover";
import "./tab-switch-cover.scss";

export function TabSwitchCover(): JSX.Element {
    const cover = tabSwitchCover;
    return (
        <Show when={cover().phase !== "hidden"}>
            <div
                class={`tab-switch-cover${cover().phase === "fading" ? " is-fading" : ""}`}
                data-pane-overlay
                aria-hidden="true"
                // One duration for the state machine and the fade: the store decides when the fade is over.
                style={{ "transition-duration": `${TAB_SWITCH_COVER_FADE_MS}ms` }}
            >
                <BrainSpinner />
            </div>
        </Show>
    );
}
