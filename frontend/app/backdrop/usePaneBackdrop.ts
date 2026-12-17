// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createMemo, createSignal, onCleanup, type Accessor } from "solid-js";
import { isLightTheme } from "@/app/menu/base-menus";
import { useSurfaceTheme } from "@/app/store/surface-theme";
import { settledWindowTheme, windowHasOwnTheme } from "../store/window-appearance";
import { themeAnsi } from "./ansi";
import { resolveBackdrop, sameResolved, type ResolvedBackdrop } from "./meta";
import { registerPaneScope, releasePaneScope, scopeVars } from "./scope";

/** The app theme backdrops step aside for: it has its own fixed contrast (spec §8, §12). */
export const BACKDROP_SUPPRESSED_THEME = "high-contrast";

const FORCED_COLORS = "(forced-colors: active)";

/** Whether the system's forced-colors mode is on, which overrides every colour a page sets (spec §12). Follows the system while the owner lives. */
function createForcedColors(): Accessor<boolean> {
    const list = typeof window !== "undefined" && typeof window.matchMedia === "function" ? window.matchMedia(FORCED_COLORS) : undefined;
    const [on, setOn] = createSignal(!!list?.matches);
    if (list && typeof list.addEventListener === "function") {
        const onChange = (e: MediaQueryListEvent) => setOn(e.matches);
        list.addEventListener("change", onChange);
        onCleanup(() => list.removeEventListener("change", onChange));
    }
    return on;
}

/**
 * Whether backdrops are suppressed now: the `high-contrast` app theme, or forced colours (spec §8, §12). One place for
 * it, read by the hook that keeps a pane's scope and by the picker's preview, so neither can draw a backdrop the other
 * has stepped aside for.
 */
export function useBackdropSuppressed(): Accessor<boolean> {
    const forced = createForcedColors();
    return () => settledWindowTheme() === BACKDROP_SUPPRESSED_THEME || forced();
}

/** Why backdrops are off now, for the Backdrop menu to say: this window's own theme, the app's default theme, or the system's forced colours. */
export type BackdropOffReason = "window-theme" | "app-theme" | "forced-colors";

/**
 * The reason backdrops are suppressed right now (the two conditions of `useBackdropSuppressed`), or undefined when they show. A plain
 * read, for a menu built as it opens. A window's own `window:theme` wins over the setting, so it also says which of the two is High Contrast.
 */
export function backdropOffReason(): BackdropOffReason | undefined {
    if (typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia(FORCED_COLORS).matches) return "forced-colors";
    if (settledWindowTheme() !== BACKDROP_SUPPRESSED_THEME) return undefined;
    return windowHasOwnTheme() ? "window-theme" : "app-theme";
}

/**
 * The backdrop a pane's meta resolves to under the app theme now, or undefined when it has none to show: no record, or
 * backdrops are suppressed. The same answer for the pane's frame and for the picker.
 */
export function useResolvedBackdrop(
    meta: () => { backdrop?: unknown; bg?: unknown } | undefined,
    suppressed?: Accessor<boolean>
): Accessor<ResolvedBackdrop | undefined> {
    // A hidden pane's header/frame does not subscribe to the settled theme: its backdrop re-derives on show (§4.5).
    const theme = useSurfaceTheme();
    const forced = createForcedColors();
    const off = suppressed ?? (() => theme() === BACKDROP_SUPPRESSED_THEME || forced());
    // The same backdrop is not a new one: every block-data update (a title, a cwd) makes a new object, and must not re-register the scope.
    return createMemo(() => (off() ? undefined : resolveBackdrop(meta(), isLightTheme(theme()) ? "light" : "dark")), undefined, { equals: sameResolved });
}

/**
 * A pane's backdrop, from its meta, kept registered as its scope (`registerPaneScope`) for as long as the pane
 * lives. It follows the app theme: a switch re-derives the same backdrop for the other side. Returns the
 * resolved backdrop (for the pane's `data-backdrop`), or undefined when the pane has none to show: no record, or
 * `high-contrast` or forced colours are on, when the pane keeps the app's tokens.
 *
 * Reads only what it is given and writes only the registry: a pane with no backdrop and no plain-colour `bg`
 * registers nothing and draws exactly as before.
 *
 * Only the pane's live frame owns its registry entry (`owner`, the default). A second frame for the same block, a
 * drag preview, resolves the same backdrop for its own `data-backdrop` and reads the live scope, but never
 * registers or releases it: its unmounting must not take the live pane's scope with it.
 */
export function usePaneBackdrop(
    blockId: string,
    meta: () => { backdrop?: unknown; bg?: unknown } | undefined,
    { owner = true }: { owner?: boolean } = {}
): () => ResolvedBackdrop | undefined {
    const resolved = useResolvedBackdrop(meta);
    const theme = useSurfaceTheme();
    if (owner) {
        createEffect(() => {
            const r = resolved();
            // The theme's terminal palette is read only for a pane that has a backdrop, once per theme change,
            // and not while the pane is hidden: the gated theme re-runs this on show.
            registerPaneScope(blockId, r ? scopeVars(r.derived, themeAnsi(theme)) : undefined);
        });
        onCleanup(() => releasePaneScope(blockId));
    }
    return resolved;
}
