// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The active app theme's terminal palette, as the transcript reads it (spec §6). Every app theme sets its own
 * `--term-*` colours, so a pane's backdrop cannot carry a table of them: it reads the ones in effect and moves each
 * to read on the pane (`scopeVars`). The palette comes from the generated token table (SPEC_INSTANT_THEME_SWITCH_2026_12_10
 * §4.4), cached per theme, shared by every pane, and read again only once the theme has settled after its paint —
 * never with getComputedStyle, never per render or per frame.
 */

import type { Accessor } from "solid-js";
import { createSignal } from "solid-js";
import { themeTokens } from "@/app/themes/theme-tokens";
import { settledWindowTheme } from "@/app/store/window-appearance";
import { hexToRgb } from "../theme/oklch";
import mapped from "./mapped-tokens.json";

/** The `--term-*` tokens the agent pane's transcript reads as syntax and status colours. */
export const ANSI_TOKENS: ReadonlyArray<string> = mapped.ansi;

/**
 * The colours a pane moves to read on its layers: the terminal palette, the editor's syntax colours (they come as one set
 * for a dark page and one for a light page, and a pane's backdrop can be the other side) and the file-type icon colours.
 */
export const TONE_TOKENS: ReadonlyArray<string> = [...mapped.ansi, ...mapped.syntax, ...mapped.glyphs];

/** A token's value as `#rrggbb`, by token. A token the theme does not set as a hex is left out. */
export type AnsiColours = Record<string, string>;

/** `#rgb` or `#rrggbb` as `#rrggbb`, or undefined for any other form (a name, `rgb()`), which is left as the theme has it. */
function plainHex(value: string): string | undefined {
    const v = value.trim();
    const short = /^#([0-9a-f])([0-9a-f])([0-9a-f])$/i.exec(v);
    const hex = short ? `#${short[1]}${short[1]}${short[2]}${short[2]}${short[3]}${short[3]}` : v;
    return /^#[0-9a-f]{6}$/i.test(hex) && hexToRgb(hex) ? hex.toLowerCase() : undefined;
}

// The palette is read once per theme, when something first asks, and again only once the theme has settled after its
// paint: never in the click and never per render (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.4). The theme is read inside
// the caller's reactive scope, so an effect that reads the palette runs again when the theme settles; the read itself
// waits for that run, so nothing is read ahead of a frame.
const [resetStamp, setResetStamp] = createSignal(0);
let current: AnsiColours | undefined;
let currentKey: string | undefined;

/**
 * The palette of `theme` (the settled theme unless a surface passes its visibility-gated
 * accessor), cached and resolved from the generated token table. Reactive: an effect that reads
 * it runs again when the theme settles. A pane with no backdrop never calls it, so no read is
 * made for it.
 */
export function themeAnsi(theme: Accessor<string> = settledWindowTheme): AnsiColours {
    const key = `${theme()}|${resetStamp()}`;
    if (key !== currentKey) {
        currentKey = key;
        const tokens = themeTokens(key.slice(0, key.lastIndexOf("|")));
        const out: AnsiColours = {};
        for (const token of TONE_TOKENS) {
            const hex = plainHex(tokens[token] ?? "");
            if (hex) out[token] = hex;
        }
        current = out;
    }
    return current!;
}

/** For tests: forget the cached palette. Effects that read it run once more, and what they read is forgotten too. */
export function resetThemeAnsi(): void {
    setResetStamp((n) => n + 1);
    // After the bump: an effect still mounted runs during it and would fill the cache from the old document.
    current = undefined;
    currentKey = undefined;
}
