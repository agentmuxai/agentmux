// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where a pane's color comes from, and its color for each role. The one place
 * that reads a block's color sources; every surface (header, ring, pills,
 * Swarm rows, the activity flash) asks here.
 * docs/specs/SPEC_WIDGET_DEFAULT_PANE_COLORS_2026_10_05.md §3.1–3.2.
 */

import { isLightTheme } from "@/app/menu/base-menus";
import { getSettingsKeyAtom } from "@/app/store/block-atom-cache";
import { currentWindowTheme, settledWindowTheme } from "@/app/store/window-appearance";
import { identitySlot, paneRoleColor, type PaneColorRole } from "./pane-color-scheme";
import type { PaletteSlot } from "@/app/theme/palette";
import { getPaneTab, type PaneTabManifest } from "@/app/store/pane-tab-registry";

/** `pick`: the pane's own "Pane Color". `agent`: the agent's identity color.
 *  `widget`: the color of the pane's widget type (Settings, else built-in). */
export type PaneHueSource = "pick" | "agent" | "widget";

export interface PaneIdentity {
    /** A legacy HSL hue: an old Pane Color pick (`frame:hue`) or widget color,
     *  read as the palette slot nearest it. */
    hslHue?: number;
    /** A palette slot id (`frame:color`, a widget's color) or the agent's
     *  identity color, `#rrggbb`: either way read as its slot (theme/palette.ts). */
    hex?: string;
    source: PaneHueSource;
}

export interface PaneIdentityOptions {
    /** `false`: only the pane's own pick or agent color counts, as for the
     *  header tail's identity count (spec §3.8). Default `true`. */
    widget?: boolean;
}

/** The manifest whose color a view uses: its own, or for a legacy view the
 *  one it stands in for (`legacyOf`). */
function colorManifest(view: string | null | undefined): PaneTabManifest | undefined {
    const manifest = getPaneTab(view);
    return manifest?.legacyOf ? getPaneTab(manifest.legacyOf) : manifest;
}

/** The `pane:colors` key a view's color is stored under: its canonical view,
 *  after aliases and `legacyOf`. */
export function widgetColorView(view: string | null | undefined): string | undefined {
    return colorManifest(view)?.view ?? (view || undefined);
}

/** Every `pane:colors` key a view's color may be stored under: its canonical
 *  view first, then its former ids (its manifest's aliases). */
export function widgetColorKeys(view: string | null | undefined): string[] {
    const key = widgetColorView(view);
    return key ? [key, ...(colorManifest(view)?.aliases ?? [])] : [];
}

/** The user's color for a view's widget type: a palette slot id (a legacy HSL
 *  hue number is still read), `null` for none, or undefined when unset. A color
 *  saved under a former id still counts. */
export function storedWidgetColor(view: string | null | undefined): string | number | null | undefined {
    const colors = getSettingsKeyAtom("pane:colors")();
    return widgetColorKeys(view)
        .map((name) => colors?.[name])
        .find((v) => v !== undefined);
}

/** The color of a widget type: the user's `pane:colors` entry, else the
 *  manifest's `defaultColor` (a slot id) or a legacy `defaultHue`. Undefined
 *  when it has none, or the user set `null`. */
export function widgetColorFor(view: string | null | undefined): string | number | undefined {
    if (!widgetColorView(view)) return undefined;
    const chosen = storedWidgetColor(view);
    if (chosen === null) return undefined;
    if (typeof chosen === "number" || typeof chosen === "string") return chosen;
    const manifest = colorManifest(view);
    return manifest?.defaultColor ?? manifest?.defaultHue;
}

/** A color value split into `paneRoleColor`'s two arguments: a number is a
 *  legacy HSL hue, a string a slot id or hex. */
function colorArgs(value: string | number | undefined): [number | undefined, string | undefined] {
    return typeof value === "number" ? [value, undefined] : [undefined, value];
}

/** The highest-precedence color source of a block: its own pick, then its
 *  agent's color, then its widget type's color. */
export function resolvePaneIdentity(
    meta: Block["meta"] | undefined,
    opts: PaneIdentityOptions = {}
): PaneIdentity | undefined {
    const pick = meta?.["frame:color"];
    if (typeof pick === "string" && pick) return { hex: pick, source: "pick" };
    const hue = meta?.["frame:hue"];
    if (typeof hue === "number") return { hslHue: hue, source: "pick" };
    const hex = meta?.["frame:activebordercolor"];
    if (typeof hex === "string" && hex) return { hex, source: "agent" };
    if (opts.widget === false) return undefined;
    const widget = widgetColorFor(meta?.view);
    if (widget === undefined) return undefined;
    const [widgetHue, widgetHex] = colorArgs(widget);
    return { hslHue: widgetHue, hex: widgetHex, source: "widget" };
}

/** A block's color for `role` in the current theme, or undefined when it has none. */
export function blockRoleColor(
    meta: Block["meta"] | undefined,
    isLightTheme: boolean,
    role: PaneColorRole,
    opts?: PaneIdentityOptions
): string | undefined {
    const id = resolvePaneIdentity(meta, opts);
    return id ? paneRoleColor(id.hslHue, id.hex, isLightTheme, role) : undefined;
}

/** The palette slot a block's color is, or undefined when it has none: what `theme/paint.ts` is asked to paint. */
export function blockIdentitySlot(meta: Block["meta"] | undefined, opts?: PaneIdentityOptions): PaletteSlot | undefined {
    const id = resolvePaneIdentity(meta, opts);
    return id ? identitySlot(id.hslHue, id.hex) : undefined;
}

/** A widget type's own color for `role` in the current theme (the top bar,
 *  the Launcher), or undefined when the type has none. */
export function widgetRoleColor(
    view: string | null | undefined,
    isLightTheme: boolean,
    role: PaneColorRole
): string | undefined {
    const color = widgetColorFor(view);
    return color === undefined ? undefined : paneRoleColor(...colorArgs(color), isLightTheme, role);
}

/** Whether the current theme is a light one. Reactive; flips once the theme has settled after its paint. */
export function isLightThemeActive(): boolean {
    const themeId = settledWindowTheme();
    return isLightTheme(themeId);
}

/**
 * Whether the theme this window has chosen is a light one (the click's choice included). For DOM chrome colours
 * computed in JS that must paint in the click's first themed frame; JS-drawn surfaces read `isLightThemeActive()`,
 * which flips after the paint (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.3).
 */
export function isLightThemeCurrent(): boolean {
    return isLightTheme(currentWindowTheme());
}
