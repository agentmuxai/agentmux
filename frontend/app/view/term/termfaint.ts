// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Faint (SGR 2, "dim") text as an ordinary colour.
//
// xterm.js's WebGL renderer, with allowTransparency on (which the terminal pane needs for its transparency and backdrop), draws a
// faint cell on an opaque band in the RGB of theme.background (we pass #00000000, so the band is black), and fades the text twice
// (about 25% of the foreground instead of 50%). The result is a black bar on a light theme and washed-out text on any theme
// (task #49370; the newest xterm beta has the same fault). SGR 90 and truecolor are drawn correctly.
//
// So the terminal never keeps the faint flag. After each SGR the attributes the next characters will be printed with are looked at:
// when faint is on, the flag is cleared and the foreground becomes the same colour the DOM renderer shows for faint, half way
// between the text colour and the theme's background (xterm's own DIM_OPACITY, 0.5), as an explicit RGB. The program's own
// attributes are put back before the next SGR is read, so `22` (normal intensity), `39` (default colour), `0` and a new colour all
// act on what the program set, not on our grey.
//
// This reaches into xterm's input handler (`_core._inputHandler.charAttributes` and `_curAttrData`), which are not public API. If
// either is missing in an xterm release, nothing is installed and the terminal behaves as before.

import type { Terminal } from "@xterm/xterm";

export type Rgb = [number, number, number];

// xterm's attribute layout (src/common/buffer/Constants.ts): colour mode and 24-bit value in `fg` and `bg`, flags above them.
const CM_MASK = 0x3000000;
const CM_DEFAULT = 0;
const CM_P16 = 0x1000000;
const CM_P256 = 0x2000000;
const CM_RGB = 0x3000000;
const RGB_MASK = 0xffffff;
const FG_INVERSE = 0x4000000;
const FG_BOLD = 0x8000000;
const FG_INVISIBLE = 0x40000000;
const BG_DIM = 0x8000000;

/** The share of the text colour a faint cell keeps; xterm.js's DIM_OPACITY. */
const FAINT_OPACITY = 0.5;

const ANSI_NAMES = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "brightBlack",
    "brightRed",
    "brightGreen",
    "brightYellow",
    "brightBlue",
    "brightMagenta",
    "brightCyan",
    "brightWhite",
] as const;

/** A CSS colour as red, green, blue (alpha ignored), or null if it isn't one of #rgb, #rrggbb, #rrggbbaa, rgb() and rgba(). */
export function parseCssColour(css: string | undefined | null): Rgb | null {
    if (!css) return null;
    const s = css.trim().toLowerCase();
    let m = /^#([0-9a-f]{3,4})$/.exec(s);
    if (m) {
        const h = m[1];
        return [parseInt(h[0] + h[0], 16), parseInt(h[1] + h[1], 16), parseInt(h[2] + h[2], 16)];
    }
    m = /^#([0-9a-f]{6})(?:[0-9a-f]{2})?$/.exec(s);
    if (m) {
        const n = parseInt(m[1], 16);
        return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
    }
    m = /^rgba?\(\s*(\d{1,3})[\s,]+(\d{1,3})[\s,]+(\d{1,3})/.exec(s);
    if (m) return [Math.min(255, +m[1]), Math.min(255, +m[2]), Math.min(255, +m[3])];
    return null;
}

/** An xterm 256-colour index as red, green, blue: 0-15 from the theme, 16-231 the colour cube, 232-255 the grey ramp. */
export function paletteColour(index: number, theme: Record<string, string | undefined> | undefined): Rgb | null {
    if (index < 0 || index > 255) return null;
    if (index < 16) return parseCssColour(theme?.[ANSI_NAMES[index]]);
    if (index < 232) {
        const i = index - 16;
        const level = (n: number) => (n === 0 ? 0 : 55 + n * 40);
        return [level(Math.floor(i / 36)), level(Math.floor(i / 6) % 6), level(i % 6)];
    }
    const g = 8 + (index - 232) * 10;
    return [g, g, g];
}

/** The colour of faint text: `fg` kept at half strength over `bg`. */
export function faintColour(fg: Rgb, bg: Rgb): Rgb {
    const mix = (a: number, b: number) => Math.round(a * FAINT_OPACITY + b * (1 - FAINT_OPACITY));
    return [mix(fg[0], bg[0]), mix(fg[1], bg[1]), mix(fg[2], bg[2])];
}

const luminance = ([r, g, b]: Rgb) => 0.2126 * r + 0.7152 * g + 0.0722 * b;

// The theme's real background per terminal: xterm is given #00000000 (see computeTheme), so it can't be read back from the options.
const backgrounds = new WeakMap<Terminal, string>();

/** Tell a terminal what its theme's background really is (computeTheme's second value), for the colour of its faint text. */
export function setFaintBackground(terminal: Terminal, css: string | null | undefined): void {
    if (css) backgrounds.set(terminal, css);
    else backgrounds.delete(terminal);
}

type AttrData = { fg: number; bg: number };
type InputHandlerLike = { charAttributes: (params: unknown) => boolean; _curAttrData?: AttrData };

/** Make `terminal` show faint text as a plain colour (see the header). Returns whether it could be installed. */
export function installFaintAsColour(terminal: Terminal): boolean {
    const handler = (terminal as unknown as { _core?: { _inputHandler?: InputHandlerLike } })._core?._inputHandler;
    if (!handler || typeof handler.charAttributes !== "function" || typeof handler._curAttrData?.fg !== "number") {
        return false;
    }
    const original = handler.charAttributes.bind(handler);
    // What the program's attributes were before we replaced the colour: `fg` as the program set it, and the `shown` value we wrote.
    let held: { fg: number; shown: number } | null = null;

    const colourOf = (attr: AttrData): Rgb | null => {
        const theme = terminal.options.theme as Record<string, string | undefined> | undefined;
        switch (attr.fg & CM_MASK) {
            case CM_DEFAULT:
                return parseCssColour(theme?.foreground);
            case CM_P16:
            case CM_P256:
                return paletteColour(attr.fg & 0xff, theme);
            case CM_RGB:
            default:
                return [(attr.fg >> 16) & 255, (attr.fg >> 8) & 255, attr.fg & 255];
        }
    };

    handler.charAttributes = (params: unknown): boolean => {
        const before = handler._curAttrData;
        if (held && before && before.fg === held.shown && !(before.bg & BG_DIM)) {
            before.fg = held.fg;
            before.bg |= BG_DIM;
        }
        held = null;

        const result = original(params);

        const attr = handler._curAttrData;
        // Inverse, bold (which may use the bright colour) and invisible text keep xterm's own faint: they are rare, and the colour is
        // not the one written in the attribute.
        if (attr && attr.bg & BG_DIM && !(attr.fg & (FG_INVERSE | FG_BOLD | FG_INVISIBLE))) {
            const fg = colourOf(attr);
            const theme = terminal.options.theme as Record<string, string | undefined> | undefined;
            let bg = parseCssColour(backgrounds.get(terminal));
            const text = parseCssColour(theme?.foreground);
            if (!bg && text) bg = luminance(text) > 127 ? [0, 0, 0] : [255, 255, 255];
            if (fg && bg) {
                const [r, g, b] = faintColour(fg, bg);
                const shown = (attr.fg & ~(CM_MASK | RGB_MASK)) | CM_RGB | (r << 16) | (g << 8) | b;
                held = { fg: attr.fg, shown };
                attr.fg = shown;
                attr.bg &= ~BG_DIM;
            }
        }
        return result;
    };
    return true;
}
