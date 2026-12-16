// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The tokens the app's JS theme consumers read, from the generated table instead of a live
 * `getComputedStyle` of the document (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.4).
 *
 * `OMARCHY_THEME_TOKENS` is generated per theme from its `[data-theme]` block over the `:root` base,
 * the light-polarity block and the Omarchy skin. A value is resolved once per theme (and window
 * opacity): `var()` references are looked up in the theme's table, `var(--window-opacity)` is the
 * window's opacity now, and a `color-mix(in srgb, …)` is evaluated to a concrete `rgb()`/`rgba()`.
 * No `getComputedStyle`, no probe element, no layout read.
 */

import { DEFAULT_THEME_ID, isKnownTheme } from "@/app/menu/base-menus";
import { BACKDROP_ALIASES } from "@/app/backdrop/aliases";
import { OMARCHY_THEME_TOKENS } from "./omarchy/omarchy-themes";

export type ThemeTokens = Readonly<Record<string, string>>;

const WINDOW_OPACITY = "--window-opacity";
const MAX_DEPTH = 16;

/**
 * The window's opacity as `:root` carries it (`--window-opacity` set inline by AppSettingsUpdater), else the base theme's.
 * On native Wayland the host adds `am-uniform-fade`, and theme.scss forces `--window-opacity: 1 !important` so the page
 * fades itself at full alpha; the effective opacity is 1 regardless of the inline value.
 */
export function windowOpacity(): string {
    if (typeof document !== "undefined") {
        const root = document.documentElement;
        if (root?.classList.contains("am-uniform-fade")) return "1";
        const inline = root?.style.getPropertyValue(WINDOW_OPACITY).trim();
        if (inline) return inline;
    }
    const fallback = OMARCHY_THEME_TOKENS[DEFAULT_THEME_ID]?.[WINDOW_OPACITY]?.trim();
    return fallback || "0.45";
}

interface Rgba {
    r: number;
    g: number;
    b: number;
    a: number;
}

function parseColor(value: string): Rgba | undefined {
    const v = value.trim();
    const hex = /^#([0-9a-f]{3,8})$/i.exec(v);
    if (hex) {
        let h = hex[1];
        if (h.length === 3 || h.length === 4) h = [...h].map((c) => c + c).join("");
        if (h.length !== 6 && h.length !== 8) return undefined;
        const n = (i: number) => parseInt(h.slice(i, i + 2), 16);
        return { r: n(0), g: n(2), b: n(4), a: h.length === 8 ? n(6) / 255 : 1 };
    }
    const rgb = /^rgba?\(\s*([\d.]+)\s*[,\s]\s*([\d.]+)\s*[,\s]\s*([\d.]+)(?:\s*[,/]\s*([\d.]+%?))?\s*\)$/i.exec(v);
    if (!rgb) return undefined;
    const rawA = rgb[4];
    const a = rawA == null ? 1 : rawA.endsWith("%") ? parseFloat(rawA) / 100 : parseFloat(rawA);
    return { r: Number(rgb[1]), g: Number(rgb[2]), b: Number(rgb[3]), a };
}

function formatColor({ r, g, b, a }: Rgba): string {
    const n = (x: number) => Math.round(Math.max(0, Math.min(255, x)));
    const alpha = Math.max(0, Math.min(1, a));
    if (alpha >= 1) return `rgb(${n(r)}, ${n(g)}, ${n(b)})`;
    return `rgba(${n(r)}, ${n(g)}, ${n(b)}, ${Math.round(alpha * 1000) / 1000})`;
}

/** The inside of a `(` at `open` through its matching `)`, or -1. */
function matchParen(text: string, open: number): number {
    let depth = 0;
    for (let i = open; i < text.length; i++) {
        if (text[i] === "(") depth++;
        else if (text[i] === ")") {
            depth--;
            if (depth === 0) return i;
        }
    }
    return -1;
}

/** Splits `text` at commas that are not inside parentheses. */
function splitArgs(text: string): string[] {
    const out: string[] = [];
    let depth = 0;
    let from = 0;
    for (let i = 0; i < text.length; i++) {
        if (text[i] === "(") depth++;
        else if (text[i] === ")") depth--;
        else if (text[i] === "," && depth === 0) {
            out.push(text.slice(from, i));
            from = i + 1;
        }
    }
    out.push(text.slice(from));
    return out;
}

function percentOf(text: string): number | undefined {
    const t = text.trim();
    const pct = /^([\d.]+)%$/.exec(t);
    if (pct) return Number(pct[1]);
    const calc = /^calc\((.+)\)$/.exec(t);
    if (calc) {
        const body = calc[1].trim();
        const times = /^([\d.]+)\s*\*\s*100%$/.exec(body);
        if (times) return Number(times[1]) * 100;
        const other = /^100%\s*\*\s*([\d.]+)$/.exec(body);
        if (other) return Number(other[1]) * 100;
        const plain = /^([\d.]+)%$/.exec(body);
        if (plain) return Number(plain[1]);
    }
    return undefined;
}

/** Replaces the first `color-mix(in srgb, <color> <percent>, <color>)` with a concrete rgb/rgba, or returns the text unchanged. */
function resolveOneColorMix(text: string): string {
    const at = text.indexOf("color-mix(");
    if (at < 0) return text;
    const end = matchParen(text, at + "color-mix".length);
    if (end < 0) return text;
    const inner = text.slice(at + "color-mix".length + 1, end);
    const args = splitArgs(inner).map((a) => a.trim());
    if (args.length !== 3) return text;
    const space = /^in\s+(\w+)$/i.exec(args[0]);
    if (!space || space[1].toLowerCase() !== "srgb") return text;
    const first = /^(.*\S)\s+((?:[\d.]+%|calc\(.+\)))$/.exec(args[1]);
    if (!first) return text;
    const pct = percentOf(first[2]);
    const c1 = parseColor(first[1]);
    const c2 = args[2].toLowerCase() === "transparent" ? { r: 0, g: 0, b: 0, a: 0 } : parseColor(args[2]);
    if (pct === undefined || !c1 || !c2) return text;
    const p = Math.max(0, Math.min(100, pct)) / 100;
    // Premultiplied sRGB interpolation: with `transparent` this is simply the colour at alpha p.
    const a = c1.a * p + c2.a * (1 - p);
    const mix = (x: number, y: number) => (a === 0 ? 0 : (x * c1.a * p + y * c2.a * (1 - p)) / a);
    return text.slice(0, at) + formatColor({ r: mix(c1.r, c2.r), g: mix(c1.g, c2.g), b: mix(c1.b, c2.b), a }) + text.slice(end + 1);
}

/** Replaces every `var(--name[, fallback])` using `lookup`. */
function substituteVars(text: string, lookup: (name: string) => string | undefined, depth: number): string {
    if (depth > MAX_DEPTH) return text;
    const at = text.indexOf("var(");
    if (at < 0) return text;
    const end = matchParen(text, at + 3);
    if (end < 0) return text;
    const inner = text.slice(at + 4, end);
    const parts = splitArgs(inner);
    const name = parts[0].trim();
    const fallback = parts.length > 1 ? parts.slice(1).join(",").trim() : undefined;
    const resolved = lookup(name) ?? (fallback !== undefined ? substituteVars(fallback, lookup, depth + 1) : undefined);
    if (resolved === undefined) return text; // not ours to resolve
    return substituteVars(text.slice(0, at) + resolved + text.slice(end + 1), lookup, depth + 1);
}

/**
 * Resolves CSS token value text to a concrete value for JS consumers: substitutes `var()` through
 * `lookup`, then evaluates `color-mix(in srgb, …)`. A value that cannot be resolved is returned as is.
 */
export function resolveCssValue(value: string, lookup: (name: string) => string | undefined, depth = 0): string {
    let out = substituteVars(value.trim(), lookup, depth);
    for (let i = 0; i < MAX_DEPTH && out.includes("color-mix("); i++) {
        const next = resolveOneColorMix(out);
        if (next === out) break;
        out = next;
    }
    return out;
}

const cache = new Map<string, ThemeTokens>();

/**
 * The resolved tokens of a bundled theme (`themeId`), cached per theme and window opacity. An unknown
 * id (a theme that was dropped, or a test name) reads the default theme's table.
 */
export function themeTokens(themeId: string | undefined | null): ThemeTokens {
    const id = isKnownTheme(themeId) ? themeId : DEFAULT_THEME_ID;
    const opacity = windowOpacity();
    const key = `${id}|${opacity}`;
    const hit = cache.get(key);
    if (hit) return hit;
    const raw = OMARCHY_THEME_TOKENS[id] ?? OMARCHY_THEME_TOKENS[DEFAULT_THEME_ID] ?? {};
    const resolve = (value: string, depth: number): string =>
        resolveCssValue(
            value,
            (name) => {
                if (name === WINDOW_OPACITY) return opacity;
                const next = raw[name];
                return next === undefined || depth > MAX_DEPTH ? undefined : resolve(next, depth + 1);
            },
            depth
        );
    const out: Record<string, string> = {};
    for (const [name, value] of Object.entries(raw)) out[name] = resolve(value, 0);
    cache.set(key, out);
    return out;
}

/** One resolved token of a theme, or undefined when the table has no such token. */
export function themeToken(themeId: string | undefined | null, name: string): string | undefined {
    return themeTokens(themeId)[name];
}

/** The theme id the settled `<html>` carries (the default when none or an unknown one is set). */
export function activeThemeId(): string {
    const fromDom = typeof document !== "undefined" ? document.documentElement?.getAttribute("data-theme") : null;
    return isKnownTheme(fromDom) ? fromDom : DEFAULT_THEME_ID;
}

/** One resolved token of the settled theme, from the table (no style read). */
export function activeThemeToken(name: string): string | undefined {
    return themeTokens(activeThemeId())[name];
}

/**
 * One of a pane scope's own custom properties (`scope` is its `[data-backdrop]` frame, whose inline style carries
 * the backdrop's tokens), resolved through its `var()` chain and the app token table, with no computed-style read.
 * A token the scope does not set inline but `_aliases.scss` re-declares on `[data-backdrop]` (aliases such as
 * `--sysinfo-cpu-color: var(--accent-color)`) is resolved from its alias value through the scope's own tokens first,
 * so it takes the backdrop's colour, not the app theme's.
 */
export function scopeTokenValue(
    scope: Element,
    name: string,
    appTokens: Readonly<Record<string, string>> = themeTokens(activeThemeId())
): string | undefined {
    const style = (scope as HTMLElement).style;
    if (!style) return undefined;
    const inlineRaw = style.getPropertyValue(name).trim();
    const raw = inlineRaw || BACKDROP_ALIASES[name];
    if (!raw) return undefined;
    const resolve = (value: string, depth: number): string =>
        resolveCssValue(
            value,
            (token) => {
                if (token === WINDOW_OPACITY) return windowOpacity();
                if (depth > MAX_DEPTH) return undefined;
                const inline = style.getPropertyValue(token).trim();
                if (inline) return resolve(inline, depth + 1);
                const alias = BACKDROP_ALIASES[token];
                if (alias !== undefined) return resolve(alias, depth + 1);
                return appTokens[token];
            },
            depth
        );
    const out = resolve(raw, 0);
    // An alias expression this resolver cannot evaluate (say a color-mix in another space) is left to the caller's
    // app-table fallback rather than returned still holding var()/color-mix().
    if (!inlineRaw && /\b(?:var|color-mix)\(/.test(out)) return undefined;
    return out;
}
