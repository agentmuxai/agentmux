// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * This window's theme and opacity: its own value when it has one (the
 * window object's meta), otherwise the channel default from Settings →
 * Appearance. See docs/specs/SPEC_PER_WINDOW_THEME_AND_OPACITY_2026_10_12.md.
 *
 * Read the theme through `currentWindowTheme()`, never the `window:theme`
 * setting directly: the setting is only the default.
 */

import { createMemo, createRoot, createSignal } from "solid-js";

import { settingsAtom } from "./config-signals";
import { DEFAULT_THEME_ID, isKnownTheme } from "@/app/menu/base-menus";
import { getApi } from "@/util/app-api";
import { makeORef } from "./mos";
import { ObjectService, WindowService } from "./services";
import { muxWindow, windowId } from "./window-identity";

type Meta = Record<string, unknown> | null | undefined;

/** A window's theme: its own, else the channel default, else the first theme; an id that is not a theme (one that was dropped) is the first theme too. */
export function themeFor(windowMeta: Meta, settings: Meta): string {
    const own = windowMeta?.["window:theme"];
    if (isKnownTheme(own as string | undefined)) return own as string;
    const dflt = settings?.["window:theme"];
    return isKnownTheme(dflt as string | undefined) ? (dflt as string) : DEFAULT_THEME_ID;
}

/** Whether a window has a theme of its own (its `window:theme`), which wins over the channel default. */
export function hasOwnTheme(windowMeta: Meta): boolean {
    const own = windowMeta?.["window:theme"];
    return isKnownTheme(own as string | undefined);
}

/**
 * A window's opacity: its own, else the channel default. The default is what
 * every window showed before windows had their own: `window:opacity` (0.8
 * when unset) when the channel is see-through, otherwise fully opaque.
 */
export function opacityFor(windowMeta: Meta, settings: Meta): number {
    const own = windowMeta?.["window:opacity"];
    if (typeof own === "number") return own;
    const seeThrough = !!(settings?.["window:transparent"] || settings?.["window:blur"]);
    if (!seeThrough) return 1.0;
    const dflt = settings?.["window:opacity"];
    return typeof dflt === "number" ? Math.max(0, Math.min(1, dflt)) : 0.8;
}

// Built on first use, not at import, so importing this module reads nothing.
let memos: { theme: () => string; opacity: () => number } | undefined;
function getMemos(): { theme: () => string; opacity: () => number } {
    memos ??= createRoot(() => ({
        theme: createMemo(() => themeFor(muxWindow()?.meta, settingsAtom())),
        opacity: createMemo(() => opacityFor(muxWindow()?.meta, settingsAtom())),
    }));
    return memos;
}

/** The theme this window resolves to. Reactive. */
export const currentWindowTheme = (): string => getMemos().theme();

/** Whether this window has a theme of its own, rather than the default. Reactive. */
export const windowHasOwnTheme = (): boolean => hasOwnTheme(muxWindow()?.meta);

/** The opacity this window resolves to (its committed value, not a drag in progress). Reactive. */
export const currentWindowOpacity = (): number => getMemos().opacity();

// The theme whose `data-theme` is on this document now. Set by
// AppSettingsUpdater after it changes the attribute, so code that reads the
// theme's CSS variables (the terminal palette) recomputes after the change,
// not before it.
const [appliedTheme, setAppliedTheme] = createSignal<string>(DEFAULT_THEME_ID);
export const appliedWindowTheme = appliedTheme;
export const markWindowThemeApplied = setAppliedTheme;

/** Give this window its own theme. Other windows don't change. */
export function setCurrentWindowTheme(themeId: string): Promise<void> {
    const id = windowId();
    if (!id) return Promise.resolve();
    return ObjectService.UpdateObjectMeta(makeORef("window", id), { "window:theme": themeId } as MetaType);
}

// This renderer's host window label, fetched once on first use.
const [ownLabel, setOwnLabel] = createSignal<string | null>(null);
let labelRequested = false;
/** This window's host label, or null until the host has answered. Reactive. */
export function currentWindowLabel(): string | null {
    if (!labelRequested) {
        labelRequested = true;
        getApi()
            .getWindowLabel()
            .then((l) => setOwnLabel(l))
            .catch((e: unknown) => console.error("[window-appearance] getWindowLabel failed:", e));
    }
    return ownLabel();
}

/**
 * A mark to take before opening a window that should inherit this window's
 * appearance. srv uses it to tell the window being opened from an earlier
 * window that had the same host label. `null` when srv can't be asked; the
 * window still opens, with the defaults.
 */
export async function markWindowOpen(): Promise<number | null> {
    if (!windowId()) return null;
    try {
        return await WindowService.MarkWindowOpen();
    } catch (e) {
        console.error("[window-appearance] MarkWindowOpen failed:", e);
        return null;
    }
}

/**
 * Ask srv to give the window with host label `newLabel`, opened after `mark`,
 * this window's theme and opacity. srv applies it whether the new window's
 * row exists yet or not.
 */
export function inheritAppearanceInto(newLabel: string | null | undefined, mark: number | null): void {
    const source = windowId();
    if (!source || !newLabel || mark == null) return;
    WindowService.InheritWindowAppearance(source, newLabel, mark).catch((e: unknown) =>
        console.error("[window-appearance] InheritWindowAppearance failed:", e)
    );
}

/** Open a window with `open` (which returns its host label) so that it starts with this window's theme and opacity. */
export async function openWindowInheriting(open: () => Promise<string>): Promise<string> {
    const mark = await markWindowOpen();
    const label = await open();
    inheritAppearanceInto(label, mark);
    return label;
}

/** Open a new window that starts with this window's theme and opacity. */
export function openNewWindowFromHere(): Promise<string> {
    return openWindowInheriting(() => getApi().openNewWindow());
}
