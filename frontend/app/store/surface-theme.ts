// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The theme a pane's JS surface paints with: the settled theme while the surface is on screen, the
 * last theme it applied while it is hidden (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.5).
 *
 * A hidden surface (a dormant pane tab, or a pane in a window tab that is not displayed) holds no
 * subscription to `settledWindowTheme`: phase B's flush does not touch it. When its visibility
 * flips to `"active"` — in the show's own task, before its first paint — the memo re-runs, reads
 * the settled theme and the surface re-themes synchronously, so a surface shown before any idle
 * step never shows a stale theme.
 */

import { createContext, createMemo, useContext, untrack, type Accessor } from "solid-js";

import type { PaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { settledWindowTheme } from "./window-appearance";

/**
 * An accessor for one surface's theme: the settled theme when `visibility()` is `"active"`, else the
 * last theme it applied (the settled theme at creation if it has never been active). While hidden it
 * reads only `visibility`, so it does not subscribe to the settled signal.
 */
export function themeForSurface(visibility: Accessor<PaneTabVisibility>): Accessor<string> {
    return createMemo<string>((prev) => {
        if (visibility() === "active") return settledWindowTheme();
        return prev ?? untrack(() => settledWindowTheme());
    });
}

const PaneSurfaceVisibilityContext = createContext<Accessor<PaneTabVisibility>>(() => "active" as const);

/** Provided per pane by `block.tsx`: the pane's own visibility, so any JS theme consumer inside it can gate on it. */
export const PaneSurfaceVisibilityProvider = PaneSurfaceVisibilityContext.Provider;

/** The visibility of the pane this component lives in; `"active"` outside any pane (a floating window, a test). */
export function usePaneSurfaceVisibility(): Accessor<PaneTabVisibility> {
    return useContext(PaneSurfaceVisibilityContext);
}

/** The gated theme for the pane this component lives in. Call in a component's or root's reactive scope. */
export function useSurfaceTheme(): Accessor<string> {
    return themeForSurface(usePaneSurfaceVisibility());
}
