// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The ONE active/dormant/hidden signal for a pane tab — Pane Tab contract v1,
 * Phase 3 (docs/specs/SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md §3 rule 5).
 *
 * It folds together what used to be three unrelated mechanisms: pane-stack
 * dormancy (`isBlockDormant`, set by pane-leaf-chrome's keep-alive slots),
 * whether the block's window tab is displayed (`useWindowTabDisplayed`, both
 * window-tab modes), and — for the browser — a DOM walk for hidden-tab
 * markers plus a `window` event to re-sync.
 *
 * - `"active"`: the user can see this tab.
 * - `"dormant"`: a kept-alive tab that isn't its pane's active one, any tab of a minimized
 *   pane (its content is laid out but hidden, so nobody can see it), or any tab of a pane
 *   behind a maximized one (`pane-magnify-hidden.ts`: its layout is kept, so a browser
 *   pane's native page would otherwise draw over the maximized pane).
 * - `"windowHidden"`: its window tab isn't displayed (wins over dormant).
 *
 * Call in the block's component scope (it reads a context) — a native
 * instance gets it as `ctx.visibility`.
 */

import { isBlockMagnifyHidden } from "@/app/block/pane-magnify-hidden";
import { isBlockMinimized } from "@/app/block/pane-minimized";
import { isBlockDormant } from "@/app/store/block-component-registry";
import type { PaneTabVisibility } from "@/app/store/pane-tab-visibility";
import { useWindowTabDisplayed } from "@/app/workspace/window-tab-visibility";
import type { Accessor } from "solid-js";

export type { PaneTabVisibility };

export function usePaneTabVisibility(blockId: string): Accessor<PaneTabVisibility> {
    const displayed = useWindowTabDisplayed();
    const inFront = useInFrontOfWindowTab(blockId);
    return () => (!displayed() ? "windowHidden" : inFront() ? "active" : "dormant");
}

/**
 * Whether the pane tab would be on screen once its window tab is shown: the front tab of its pane, not minimized,
 * not behind a maximized pane. Unlike `usePaneTabVisibility` it does not depend on whether the window tab is
 * shown now (`"windowHidden"` wins over `"dormant"` there), so a window tab that is about to be shown can tell
 * the tabs it will show from the ones it keeps behind them.
 */
export function useInFrontOfWindowTab(blockId: string): Accessor<boolean> {
    const dormant = isBlockDormant(blockId);
    const minimized = isBlockMinimized(blockId);
    // Its tile keeps its layout behind a maximized pane (`visibility: hidden`), so it is not on screen either: the
    // front member of a pane behind a maximized one is dormant, which collapses a browser pane's native page.
    const magnifyHidden = isBlockMagnifyHidden(blockId);
    return () => !(dormant() || minimized() || magnifyHidden());
}
