// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent pane's watermark tile: the agent's name, rotated, twice per tile (the second copy half a tile along, so the repeat
 * reads as bricks), as one SVG that `.agent-view` paints as a repeating background image (`--agent-watermark`). One image, no
 * element, no animation; the pane's own surface stays underneath.
 * docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4.
 */

/** The tile's size in CSS px. The SVG is drawn at this size and the background repeats it at the same size. */
export const TILE_W = 360;
export const TILE_H = 240;
/** The rotation of the name, degrees: up and to the right. */
export const TILE_ANGLE = -30;
/** A name over this many characters is cut with an ellipsis. */
export const NAME_MAX = 16;

/** The glyphs come from the OS: an SVG used as an image cannot load the app's web fonts. */
const FONT_STACK = "-apple-system, Segoe UI, SF Pro Display, system-ui, DejaVu Sans, Cantarell, Helvetica Neue, Arial, sans-serif";
/** The widest a rotated name may run along its line, so its horizontal reach is about 90% of the tile's width. */
const MAX_RUN = (TILE_W * 0.9) / Math.cos((Math.abs(TILE_ANGLE) * Math.PI) / 180);
/** A bold sans glyph is about this wide, in ems, on average. */
const GLYPH_EM = 0.62;
const MAX_FONT_PX = 64;
const MIN_FONT_PX = 14;

/** A control character or a line or paragraph separator: shown as a space, never as itself. */
function isBlankOrControl(ch: string): boolean {
    const code = ch.charCodeAt(0);
    return code < 32 || code === 127 || code === 160 || code === 0x2028 || code === 0x2029;
}

/** What the tile shows of an agent's name: no host part, no control characters, cut at `NAME_MAX`. Empty when nothing is left. */
export function watermarkName(raw: string | undefined | null): string {
    const clean = Array.from(raw ?? "", (ch) => (isBlankOrControl(ch) ? " " : ch)).join("").trim();
    const name = clean.split("@")[0].trim();
    const letters = Array.from(name);
    return letters.length > NAME_MAX ? `${letters.slice(0, NAME_MAX - 1).join("")}…` : name;
}

/** The name as XML text: `&`, `<`, `>` and quotes escaped, so any name is text and never markup. */
export function escapeXml(text: string): string {
    return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&apos;");
}

/** The font size, in px, at which a name of `length` characters runs as long as `MAX_RUN` (capped for short names). */
export function fontSizeFor(length: number): number {
    const fitted = MAX_RUN / (Math.max(1, length) * GLYPH_EM);
    return Math.round(Math.min(MAX_FONT_PX, Math.max(MIN_FONT_PX, fitted)) * 10) / 10;
}

/** The SVG of one tile, or undefined when there is no name to show. `color` is `#rrggbb`; `alpha` is the ink's opacity, 0 to 1. */
export function watermarkSvg(rawName: string | undefined | null, color: string, alpha: number): string | undefined {
    const name = watermarkName(rawName);
    if (!name) return undefined;
    if (!/^#[0-9a-fA-F]{6}$/.test(color)) return undefined;
    const length = Array.from(name).length;
    const size = fontSizeFor(length);
    const run = Math.min(MAX_RUN, length * GLYPH_EM * size);
    const text = escapeXml(name);
    // Two names per tile, half a tile apart, each also drawn one tile over in every direction, so the part of a name that
    // crosses the tile's edge comes in from the next tile and there is no seam.
    const places: Array<[number, number]> = [
        [TILE_W * 0.25, TILE_H * 0.25],
        [TILE_W * 0.75, TILE_H * 0.75],
    ];
    const names: string[] = [];
    for (const [x, y] of places) {
        for (const dx of [-TILE_W, 0, TILE_W]) {
            for (const dy of [-TILE_H, 0, TILE_H]) {
                names.push(`<text transform="translate(${x + dx} ${y + dy}) rotate(${TILE_ANGLE})" textLength="${Math.round(run)}" lengthAdjust="spacingAndGlyphs">${text}</text>`);
            }
        }
    }
    const a = Math.round(Math.min(1, Math.max(0, alpha)) * 1000) / 1000;
    return (
        `<svg xmlns="http://www.w3.org/2000/svg" width="${TILE_W}" height="${TILE_H}" viewBox="0 0 ${TILE_W} ${TILE_H}">` +
        `<g fill="${color}" fill-opacity="${a}" font-family="${FONT_STACK}" font-weight="700" font-size="${size}" text-anchor="middle" dominant-baseline="central">` +
        names.join("") +
        `</g></svg>`
    );
}

const urls = new Map<string, string | undefined>();

/**
 * The CSS `url(...)` value of a tile, memoised by name, colour and alpha: every pane of the same agent shares one string, and
 * so one decoded image. Undefined when there is no name or the colour is not `#rrggbb`.
 */
export function watermarkUrl(rawName: string | undefined | null, color: string, alpha: number): string | undefined {
    const key = [watermarkName(rawName), color, Math.round(alpha * 1000)].join("::");
    if (urls.has(key)) return urls.get(key);
    const svg = watermarkSvg(rawName, color, alpha);
    const url = svg ? `url("data:image/svg+xml,${encodeURIComponent(svg)}")` : undefined;
    // A few dozen at most (an agent, a theme, a level); the map is cleared if it ever grows past a hundred.
    if (urls.size >= 100) urls.clear();
    urls.set(key, url);
    return url;
}
