// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * This window's theme and opacity: its own value when it has one (the
 * window object's meta), otherwise the channel default from Settings →
 * Appearance. See docs/specs/SPEC_PER_WINDOW_THEME_AND_OPACITY_2026_10_12.md.
 *
 * Read the theme through `currentWindowTheme()`, never the `window:theme`
 * setting directly: the setting is only the default.
 *
 * A theme change has two phases (docs/specs/SPEC_INSTANT_THEME_SWITCH_2026_12_10.md).
 * **Phase A** is the click's own task: set the choice, write the three attributes on <html>, and queue phase B. The
 * browser's next frame paints the window in the new CSS and no JS runs in it. **Phase B** runs after that frame: the
 * JS theme consumers re-run (`markWindowThemeSettled`), then the choice is saved. A JS consumer reads
 * `settledWindowTheme()`, never `currentWindowTheme()`: the former flips after the paint, the latter flips in the click.
 */

import { createEffect, createMemo, createRoot, createSignal } from "solid-js";

import { settingsAtom } from "./config-signals";
import { DEFAULT_THEME_ID, isKnownTheme, isLightTheme } from "@/app/menu/base-menus";
import { getApi } from "@/util/app-api";
import { beginThemeClick, type ThemeTiming } from "@/perf/theme-timing";
import { afterPaint } from "@/perf/instant-path";
import { getObjectValue, makeORef } from "./mos";
import { applyThemeAttrs, clearRememberedTheme, clearThemeAttrs, rememberTheme, themeScopes } from "./theme-scope";
import { ObjectService, WindowService } from "./services";
import { activeTabId, muxWindow, windowId } from "./window-identity";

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

// The choice the person just made in the logo menu. It wins over the meta until its own write comes back, so the
// checkmark and the window change in the click and nothing can snap the theme back in between (spec §4.1, §4.6).
const [themeChoice, setThemeChoice] = createSignal<string | undefined>(undefined);
// What the window resolved to (its meta, else the setting) when the choice was made: a resolved theme that is neither
// the choice nor this means the choice's write did not land and settings or another writer then changed the theme. The
// stale choice is then dropped, so a failed save cannot mask every later change for ever.
let choiceBaseTheme: string | undefined;

// Built on first use, not at import, so importing this module reads nothing.
let memos: { theme: () => string; opacity: () => number } | undefined;
function getMemos(): { theme: () => string; opacity: () => number } {
    memos ??= createRoot(() => {
        // A resolution that is neither the choice, what it replaced, nor one of our own writes in flight means another
        // writer, or a settings change, changed the theme after a choice that did not land: drop the stale choice so
        // that theme is shown. Our own (possibly older) write's echo is not someone else's choice.
        createEffect(() => {
            const choice = themeChoice();
            if (!choice) return;
            const resolved = themeFor(muxWindow()?.meta, settingsAtom());
            if (resolved === choice || resolved === choiceBaseTheme) return;
            if (resolved === writingTheme || resolved === queuedWrite?.theme) return;
            choiceBaseTheme = undefined;
            setThemeChoice(undefined);
        });
        return {
            theme: createMemo(() => themeChoice() ?? themeFor(muxWindow()?.meta, settingsAtom())),
            opacity: createMemo(() => opacityFor(muxWindow()?.meta, settingsAtom())),
        };
    });
    return memos;
}

/** The theme this window resolves to, including a choice not yet written. Reactive; flips in the click. */
export const currentWindowTheme = (): string => getMemos().theme();

/** Whether this window has a theme of its own, rather than the default. Reactive. */
export const windowHasOwnTheme = (): boolean => hasOwnTheme(muxWindow()?.meta);

/** The opacity this window resolves to (its committed value, not a drag in progress). Reactive. */
export const currentWindowOpacity = (): number => getMemos().opacity();

// The theme whose `data-theme` is on this document and whose JS consumers have run. It flips after the frame that
// painted the change, never in the click: code that reads the theme's CSS variables (terminals, backdrops, canvas)
// recomputes after the colours are on screen, not before them.
const [settledTheme, setSettledTheme] = createSignal<string>(DEFAULT_THEME_ID);
export const settledWindowTheme = settledTheme;
export const markWindowThemeSettled = setSettledTheme;

// The theme id written to <html>. Phase A sets it in the same task as the attributes, so the render reaction can tell
// its own change from one that came from settings or another writer. `undefined` until the first apply, so startup
// writes the attributes (and the skin) even when the theme is the default one.
let appliedTheme: string | undefined;
// The current apply. Every queued phase B checks it, so only the last click settles (spec §4.7).
let themeGeneration = 0;

/** The number of mounted panes in the displayed tab, for the perf line. A store read, no layout. */
function displayedPaneCount(): number {
    const tabId = activeTabId();
    if (!tabId) return 0;
    return getObjectValue<Tab>(makeORef("tab", tabId))?.blockids?.length ?? 0;
}

/**
 * Writes the theme attributes for the next frame: on the scoped elements when the shell is mounted,
 * else on `<html>`. `data-skin` stays on `<html>` (it is constant, so it restyles nothing on a click).
 * No reads, no layout (spec §4.8).
 */
function writeDocumentTheme(theme: string): void {
    if (typeof document === "undefined") return;
    const root = document.documentElement;
    if (!root) return;
    const light = isLightTheme(theme);
    rememberTheme(theme, light);
    if (root.getAttribute("data-skin") !== "omarchy") root.setAttribute("data-skin", "omarchy");
    const scopes = themeScopes();
    if (scopes.length === 0) {
        applyThemeAttrs(root, theme, light);
    } else {
        for (const el of scopes) applyThemeAttrs(el, theme, light);
    }
    appliedTheme = theme;
    // A polarity flip changes root-level variables that the light-only rules supply by inheritance
    // (color-scheme, the seat and model edge colours) and that the `[data-theme-polarity="light"] &`
    // selectors match through the <html> ancestor. Keeping <html>'s marker in step costs the root
    // restyle on that click, and only that click: a palette change within one polarity stays scoped.
    if (light !== (root.getAttribute("data-theme-polarity") === "light")) {
        if (light) root.setAttribute("data-theme-polarity", "light");
        else root.removeAttribute("data-theme-polarity");
    }
}

/** Phase B: the whole document takes the theme, so hidden window tabs restyle once, after the paint. */
function hoistDocumentTheme(theme: string): void {
    if (typeof document === "undefined") return;
    const root = document.documentElement;
    if (!root) return;
    applyThemeAttrs(root, theme, isLightTheme(theme));
    for (const el of themeScopes()) clearThemeAttrs(el);
    // A tab that stopped being the displayed one between the click and here carries no theme of its own.
    for (const el of document.querySelectorAll<HTMLElement>("[data-theme-tab]")) clearThemeAttrs(el);
    clearRememberedTheme();
}

/**
 * Apply a theme the person picked: this window paints in it in the next frame, the JS theme settles after that, and
 * the choice is written once. Nothing here reads the page, awaits, or calls the host (spec §4.2, §4.3).
 */
export function applyTheme(themeId: string): void {
    if (!isKnownTheme(themeId) || typeof document === "undefined") return;
    const timing = beginThemeClick(themeId, displayedPaneCount);
    const began = performance.now();
    choiceBaseTheme = themeFor(muxWindow()?.meta, settingsAtom());
    writeDocumentTheme(themeId);
    const generation = ++themeGeneration;
    setThemeChoice(themeId);
    timing.applied(performance.now() - began);
    afterPaint(() => settleTheme(generation, themeId, timing));
}

/**
 * Apply a theme that did not come from the logo menu (the channel default changed, another writer set this window's
 * theme, or the window started): the same phase A, no choice and no write back.
 */
export function syncWindowTheme(): void {
    const theme = currentWindowTheme();
    if (theme === appliedTheme || typeof document === "undefined") return;
    writeDocumentTheme(theme);
    const generation = ++themeGeneration;
    afterPaint(() => settleTheme(generation, theme));
}

/** Phase B: the JS theme consumers re-run after the paint, then a click's choice is saved. */
function settleTheme(generation: number, theme: string, timing?: ThemeTiming): void {
    if (generation !== themeGeneration) {
        timing?.cancel();
        return;
    }
    // A window that is not on screen (minimised, another desktop) paints nothing: apply its phase A attributes
    // and wait for its next show/focus to hoist and settle, so it never re-renders while backgrounded (§4.5).
    if (deferSettleWhileHidden(generation, theme, timing)) return;
    settleThemeNow(generation, theme, timing);
}

/** Runs the settle (hoist, JS consumers, persist) unless a newer theme has superseded it since it was queued. */
function settleThemeNow(generation: number, theme: string, timing?: ThemeTiming): void {
    if (generation !== themeGeneration) {
        timing?.cancel();
        return;
    }
    timing?.settleStarted();
    const began = performance.now();
    // The themed frame is on screen: let the whole document take it now, so hidden
    // window tabs restyle once, off the click's frame (spec §4.8).
    hoistDocumentTheme(theme);
    markWindowThemeSettled(theme);
    const settleTaskMs = performance.now() - began;
    timing?.settled(settleTaskMs);
    if (timing) enqueueWrite(theme, generation);
}

let cancelDeferredSettle: (() => void) | undefined;

/** True when the settle was moved to the window's next show/focus (it is hidden now). */
function deferSettleWhileHidden(generation: number, theme: string, timing?: ThemeTiming): boolean {
    if (typeof document === "undefined" || document.visibilityState !== "hidden") return false;
    cancelDeferredSettle?.();
    const run = () => {
        cleanup();
        if (generation !== themeGeneration) {
            timing?.cancel();
            return;
        }
        settleThemeNow(generation, theme, timing);
    };
    const onVisible = () => {
        if (document.visibilityState !== "hidden") run();
    };
    const cleanup = () => {
        document.removeEventListener("visibilitychange", onVisible);
        if (typeof window !== "undefined") window.removeEventListener("focus", run);
        if (cancelDeferredSettle === cleanup) cancelDeferredSettle = undefined;
    };
    document.addEventListener("visibilitychange", onVisible);
    if (typeof window !== "undefined") window.addEventListener("focus", run);
    cancelDeferredSettle = cleanup;
    return true;
}

// One write per settled choice, in order: a click while a write is in flight is written after it, so the last choice
// is what srv ends with (spec §4.6).
interface QueuedWrite {
    theme: string;
    generation: number;
    attempts?: number;
}
let writing = false;
let queuedWrite: QueuedWrite | undefined;
// The theme of the write in flight, if any: its echo is ours, even when a later click is already the choice.
let writingTheme: string | undefined;

function enqueueWrite(theme: string, generation: number): void {
    if (generation !== themeGeneration) return;
    queuedWrite = { theme, generation };
    drainWrites();
}

/**
 * Writes the queued choice, one at a time. A failed write keeps the theme on screen and retries it with a bounded
 * back-off; after that it is left for the next click or echo (spec §4.6). A newer choice drops the old one.
 */
function drainWrites(): void {
    if (writing) return;
    writing = true;
    const next = (): void => {
        const item = queuedWrite;
        queuedWrite = undefined;
        if (!item || item.generation !== themeGeneration) {
            writing = false;
            if (queuedWrite) drainWrites();
            return;
        }
        writingTheme = item.theme;
        setCurrentWindowTheme(item.theme).then(
            () => {
                if (!windowId()) {
                    // Nothing was written (this window is not addressable): there is no echo to wait for.
                    choiceBaseTheme = undefined;
                    setThemeChoice(undefined);
                } else if (
                    item.generation === themeGeneration &&
                    themeChoice() === item.theme &&
                    muxWindow()?.meta?.["window:theme"] === item.theme
                ) {
                    // The echo carries this choice: the meta is the truth again, so nothing can snap back.
                    setThemeChoice(undefined);
                }
                writingTheme = undefined;
                next();
            },
            (e: unknown) => {
                console.error("[window-appearance] theme write failed:", e);
                writingTheme = undefined;
                const attempts = (item.attempts ?? 0) + 1;
                if (attempts > 2 || item.generation !== themeGeneration) {
                    next();
                    return;
                }
                setTimeout(() => {
                    if (item.generation === themeGeneration && !queuedWrite) queuedWrite = { ...item, attempts };
                    next();
                }, 400 * attempts);
            }
        );
    };
    next();
}

/** Give this window its own theme. Other windows don't change. The write, not the UI; `applyTheme` is the click. */
export function setCurrentWindowTheme(themeId: string): Promise<void> {
    const id = windowId();
    if (!id) return Promise.resolve();
    return ObjectService.UpdateObjectMeta(makeORef("window", id), { "window:theme": themeId } as MetaType);
}

/** For tests: forget every theme in flight and start again from the current state. Not used by the app. */
export function __resetWindowThemeForTests(): void {
    themeGeneration++;
    queuedWrite = undefined;
    writing = false;
    appliedTheme = undefined;
    choiceBaseTheme = undefined;
    writingTheme = undefined;
    setThemeChoice(undefined);
    markWindowThemeSettled(DEFAULT_THEME_ID);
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
        return await WindowService.MarkWindowOpen(); // instant-path: allow opening a window, not the theme click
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
    const mark = await markWindowOpen(); // instant-path: allow opening a window, not the theme click
    const label = await open(); // instant-path: allow opening a window, not the theme click
    inheritAppearanceInto(label, mark);
    return label;
}

/** Open a new window that starts with this window's theme and opacity. */
export function openNewWindowFromHere(): Promise<string> {
    return openWindowInheriting(() => getApi().openNewWindow());
}
