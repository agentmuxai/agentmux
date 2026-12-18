// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane's colour scope (docs/specs/SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md §7): the custom properties one pane
 * carries on its own element so everything inside it reads its backdrop, not the window's theme. `scopeVars` turns a
 * derived backdrop into those properties; the registry keeps each block's set in a signal so a pane's chrome and its
 * view see the same one; `PaneScope` (PaneScope.tsx) puts them on a div.
 *
 * The properties are the backdrop's own (`--surface*`, `--ink-*`, `color-scheme`) and the app's existing tokens,
 * re-pointed at them, so a stylesheet written for the theme works unchanged inside a pane. Aliases built on those
 * tokens are re-resolved for the pane by `_aliases.scss` (scripts/gen-backdrop-aliases.mjs).
 */

import { createSignal, type Accessor } from "solid-js";
import { hexToRgb, oklchOfHex } from "../theme/oklch";
import { contrastRatio } from "../block/pane-color-scheme";
import type { AnsiColours } from "./ansi";
import { toneMove, type DerivedBackdrop, type Surfaces } from "./ink";
import mapped from "./mapped-tokens.json";

export type ScopeVars = Record<string, string>;

/**
 * The existing tokens a pane re-points (mapped-tokens.json, which scripts/gen-backdrop-aliases.mjs reads too, §7.3):
 * what a window theme sets, and what a pane reads it from instead.
 */
export const SURFACE_TOKEN_MAP: Readonly<Record<string, string>> = mapped.surface;
/** The ink-coloured tokens: each is read from the backdrop property named here. */
export const INK_TOKEN_MAP: Readonly<Record<string, string>> = mapped.ink;

/** Every existing token a pane scope re-points: the generator of `_aliases.scss` starts its search from these. */
export const MAPPED_TOKENS: ReadonlyArray<string> = [...Object.keys(SURFACE_TOKEN_MAP), ...Object.keys(INK_TOKEN_MAP), ...mapped.channels];

/** `r, g, b` of a `#rrggbb`, the form `rgba(var(--accent-color-rgb), 0.2)` takes. */
function rgbTriplet(hex: string): string | undefined {
    const rgb = hexToRgb(hex.slice(0, 7));
    return rgb ? rgb.map((c) => Math.round(c * 255)).join(", ") : undefined;
}

/** What the transcript's terminal-palette colours are held to on a pane's surfaces (WCAG, as for muted text). */
export const ANSI_CONTRAST = 4.5;

/** What a file-type icon colour is held to: it is a graphic, not text (WCAG 1.4.11), and its shape and label carry the type. */
export const GLYPH_CONTRAST = 3;
const GLYPH_SET: ReadonlySet<string> = new Set(mapped.glyphs);

/**
 * What code colours are held to: a margin over 4.5, since a coloured token of a given lightness is not as luminous as a
 * grey one, and a little over 5 so that the editor's active line (a tint of the accent, which lowers the contrast of the
 * text on it by about 3%) still leaves it at 5.
 */
export const SYNTAX_CONTRAST = 5.3;
const SYNTAX_SET: ReadonlySet<string> = new Set(mapped.syntax);

/**
 * The lightness (OKLCH L) code colours are kept to inside a pane: at least this on a dark page, at most this on a light
 * one. Highlighted code in a Files preview or a transcript carries one fixed palette for a dark page and one for a light
 * page (Shiki), so a mid-tone backdrop is not served by either; a token at this lightness reads on all three layers.
 */
export function codeLightness(surfaces: Surfaces): number {
    const grey = readableOn("#808080", surfaces, SYNTAX_CONTRAST + 0.5); // colour: fixed (a neutral start for the search; only its lightness is used)
    return Math.round((oklchOfHex(grey)?.l ?? 0.5) * 1000) / 1000;
}

/**
 * A palette colour moved, in lightness only, to read on all three of the pane's layers. The layer that is hardest for
 * the colour changes as it moves (a colour that clears the raised layer can still miss the overlay one), so it is
 * moved again against whichever layer it is worst on, until it reads on all of them or stops moving.
 */
function readableOn(hex: string, surfaces: Surfaces, min: number = ANSI_CONTRAST): string {
    const layers = [surfaces.surface, surfaces.raised, surfaces.overlay];
    let out = hex;
    for (let pass = 0; pass < layers.length + 1; pass++) {
        const worst = layers.reduce((a, b) => (contrastRatio(out, b) < contrastRatio(out, a) ? b : a));
        if (contrastRatio(out, worst) >= min) break;
        const next = toneMove(out, worst, min).hex;
        if (next === out) break;
        out = next;
    }
    return out;
}

/**
 * A pane's identity colour (the hue its tab shows; the agent pane's working-status text and spinner use it) as it reads
 * inside the pane: kept as it is when it already reaches 4.5:1 on all three of the pane's layers, otherwise moved in
 * lightness only, so its hue stays. A pane with no backdrop keeps the colour as it was.
 */
export function identityInPane(hex: string | undefined, derived: DerivedBackdrop): string | undefined {
    return hex ? readableOn(hex, derived.surfaces) : hex;
}

/**
 * The custom properties for a pane's inline style, from what `deriveInk` made of its backdrop. `ansi` is the active
 * app theme's terminal palette (`themeAnsi`): each colour in it is set again on the pane, moved to read there, for the
 * transcript's syntax and status colours (spec §6). Without it the pane sets none, and they stay the theme's.
 */
export function scopeVars(derived: DerivedBackdrop, ansi?: AnsiColours): ScopeVars {
    const { surfaces, ink } = derived;
    const vars: ScopeVars = {
        "color-scheme": derived.scheme,
        "--surface": surfaces.surface,
        "--surface-raised": surfaces.raised,
        "--surface-overlay": surfaces.overlay,
        "--ink-text": ink.text,
        "--ink-muted": ink.muted,
        "--ink-faint": ink.faint,
        "--ink-border": ink.border,
        "--ink-divider": ink.divider,
        "--ink-accent": ink.accent,
        "--ink-error": ink.error,
        "--ink-warning": ink.warning,
        "--ink-success": ink.success,
        "--ink-info": ink.info,
        "--ink-attention": ink.attention,
        "--ink-on-attention": ink.onAttention,
        "--ink-on-accent": ink.onAccent,
        "--code-l": String(codeLightness(surfaces)),
        "--ink-focus": ink.focus,
        "--ink-hover": ink.hover,
        "--ink-selected": ink.selected,
    };
    for (const [token, value] of Object.entries(SURFACE_TOKEN_MAP)) vars[token] = value;
    for (const [token, source] of Object.entries(INK_TOKEN_MAP)) vars[token] = `var(${source})`;
    // `rgba(var(--accent-color-rgb), a)` is how the theme tints with the accent, and it needs the channels, not a colour.
    const triplet = rgbTriplet(ink.accent);
    if (triplet) vars["--accent-color-rgb"] = triplet;
    for (const [token, hex] of Object.entries(ansi ?? {})) vars[token] = readableOn(hex, surfaces, GLYPH_SET.has(token) ? GLYPH_CONTRAST : SYNTAX_SET.has(token) ? SYNTAX_CONTRAST : ANSI_CONTRAST);
    return vars;
}

/**
 * A pane's properties for a panel it opens outside itself (a menu, a popover, a tooltip; spec §7.4): the same ink, on
 * the overlay layer. Every token that is the pane's own surface inside the pane is the overlay surface here, so the
 * panel is a step above the pane it lies over and never the same colour as it.
 */
export function overlayScopeVars(vars: ScopeVars): ScopeVars {
    const out: ScopeVars = { ...vars };
    for (const [token, value] of Object.entries(SURFACE_TOKEN_MAP)) {
        if (value.includes("var(--surface)")) out[token] = value.replaceAll("var(--surface)", "var(--surface-overlay)");
    }
    return out;
}

/**
 * The same scope values plus inherited `--lx-*` shadows (scoped theme tokens, SPEC_INSTANT_THEME_SWITCH_2026_12_10
 * §4.8): the theme tokens are registered non-inherited, so each element's own token declaration reads the shadow a
 * backdrop scope carries down its subtree (`var(--lx-<token>, <theme value>)`).
 */
export function mirrorScopeVars(vars: ScopeVars): ScopeVars {
    const out: ScopeVars = {};
    for (const [name, value] of Object.entries(vars)) {
        out[name] = value;
        if (name.startsWith("--") && !name.startsWith("--lx-")) out[`--lx-${name.slice(2)}`] = value;
    }
    return out;
}

// ── The registry: one signal per block ──────────────────────────────────────

const scopes = new Map<string, ReturnType<typeof createSignal<ScopeVars | undefined>>>();

function slot(blockId: string) {
    let s = scopes.get(blockId);
    if (!s) {
        s = createSignal<ScopeVars | undefined>(undefined);
        scopes.set(blockId, s);
    }
    return s;
}

/** Set (or, with `undefined`, clear) the properties a block's pane carries. Readers of `getPaneScope` update. */
export function registerPaneScope(blockId: string, vars: ScopeVars | undefined): void {
    slot(blockId)[1](vars);
}

/** A block's scope as a signal; `undefined` while it has none. Safe to read before it is registered. */
export function getPaneScope(blockId: string): Accessor<ScopeVars | undefined> {
    return slot(blockId)[0];
}

/** Forget a block that is gone, so the registry doesn't keep every block it has ever held. */
export function releasePaneScope(blockId: string): void {
    const s = scopes.get(blockId);
    if (!s) return;
    s[1](undefined);
    scopes.delete(blockId);
}
