// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent pane's watermark tile: the agent's name, rotated, twice per tile (the second copy half a tile along, so the repeat
 * reads as bricks), as one SVG that `.agent-view` paints as a repeating background image (`--agent-watermark`). One image, no
 * element, no animation; the pane's own surface stays underneath.
 * docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4.
 */

/** The rotation of the name, degrees: up and to the right. */
export const TILE_ANGLE = -30;
/** A name over this many characters is cut with an ellipsis. */
export const NAME_MAX = 16;

/** The glyphs come from the OS: an SVG used as an image cannot load the app's web fonts. */
const FONT_STACK = "-apple-system, Segoe UI, SF Pro Display, system-ui, DejaVu Sans, Cantarell, Helvetica Neue, Arial, sans-serif";
const COS = Math.cos((Math.abs(TILE_ANGLE) * Math.PI) / 180);
const SIN = Math.sin((Math.abs(TILE_ANGLE) * Math.PI) / 180);
/** The longest a rotated name runs along its line, so a long name is not larger than a pane is wide. */
const MAX_RUN = 330 / COS;
/** A bold sans glyph is about this wide, in ems, on average. */
const GLYPH_EM = 0.62;
const MAX_FONT_PX = 64;
const MIN_FONT_PX = 14;
/** The space between a name and the next one along its line, and between two lines, in font sizes. */
const GAP_EM = 1.6;
const LINE_EM = 2.1;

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

/** What one character of a name is worth, in ems: a wide (CJK, kana, hangul, full-width) character about 1, an emoji a little more, a combining mark 0, the rest the average of a bold sans. */
export function glyphEm(ch: string): number {
    const code = ch.codePointAt(0) ?? 0;
    if (code >= 0x300 && code <= 0x36f) return 0;
    if (code >= 0x1f000) return 1.1;
    if (code >= 0x2e80) return 1;
    return GLYPH_EM;
}

/** How long a name runs, in ems of its font size. */
export function nameWidthEm(name: string): number {
    return Array.from(name).reduce((sum, ch) => sum + glyphEm(ch), 0);
}

/** The font size, in px, at which a name `em` ems long runs as long as `MAX_RUN` (capped for short names). */
export function fontSizeFor(em: number): number {
    const fitted = MAX_RUN / Math.max(GLYPH_EM, em);
    return Math.round(Math.min(MAX_FONT_PX, Math.max(MIN_FONT_PX, fitted)) * 10) / 10;
}

/** Where the copies of a name fall: the tile's size and, for each of its two names, the centres of every copy that touches the tile. */
export interface TileGeometry {
    width: number;
    height: number;
    /** The centres of the copies to draw: the two names of the brick, and the neighbours that cross the tile's edge. */
    copies: Array<{ x: number; y: number }>;
}

/**
 * Whether two copies of a name whose centres are `(vx, vy)` apart touch: they lie along the same rotated line (closer to it than
 * `minPerp`) and overlap along it (nearer than `run` plus the gap).
 */
export function copiesTouch(vx: number, vy: number, run: number, size: number): boolean {
    const along = vx * COS - vy * SIN;
    const perp = -vx * SIN - vy * COS;
    return Math.abs(perp) < size * LINE_EM && Math.abs(along) < run + size * GAP_EM;
}

const geometries = new Map<string, TileGeometry>();

/**
 * The smallest tile (by area, in steps of 10 px) in which no copy of a name touches another, for a name that runs `run` px along its
 * line at font size `size`. The tile repeats in a brick: its second name is half a tile along and half a tile down from its first.
 * Every copy that touches the tile is in `copies`, so a name crossing the tile's edge comes in from the next tile and no seam shows.
 */
export function tileGeometry(run: number, size: number): TileGeometry {
    const key = `${Math.round(run)}:${size}`;
    const known = geometries.get(key);
    if (known) return known;
    const reachX = run * COS + size * SIN;
    let best: { w: number; h: number } | undefined;
    for (let w = 80; w <= Math.max(400, reachX * 3) && w <= 1600; w += 10) {
        for (let h = 60; h <= 900; h += 10) {
            if (best && w * h >= best.w * best.h) continue;
            let clear = true;
            for (let i = -6; i <= 6 && clear; i++) {
                for (let j = -6; j <= 6 && clear; j++) {
                    for (const [ox, oy] of [[0, 0], [w / 2, h / 2]]) {
                        if ((i === 0 && j === 0 && ox === 0) || (i === 0 && j === 0 && oy === 0 && ox === 0)) continue;
                        if (copiesTouch(i * w + ox, j * h + oy, run, size)) {
                            clear = false;
                            break;
                        }
                    }
                }
            }
            if (clear) best = { w, h };
        }
    }
    const { w, h } = best ?? { w: 400, h: 400 };
    const hx = (run / 2) * COS + (size / 2) * SIN;
    const hy = (run / 2) * SIN + (size / 2) * COS;
    const copies: Array<{ x: number; y: number }> = [];
    for (const [cx, cy] of [[w / 4, h / 4], [(3 * w) / 4, (3 * h) / 4]]) {
        for (let i = -4; i <= 4; i++) {
            for (let j = -8; j <= 8; j++) {
                const x = cx + i * w;
                const y = cy + j * h;
                if (x + hx > 0 && x - hx < w && y + hy > 0 && y - hy < h) copies.push({ x, y });
            }
        }
    }
    const geometry = { width: w, height: h, copies };
    geometries.set(key, geometry);
    return geometry;
}

/** The SVG of one tile, or undefined when there is no name to show. `color` is `#rrggbb`; `alpha` is the ink's opacity, 0 to 1. */
export function watermarkSvg(rawName: string | undefined | null, color: string, alpha: number): string | undefined {
    const name = watermarkName(rawName);
    if (!name) return undefined;
    if (!/^#[0-9a-fA-F]{6}$/.test(color)) return undefined;
    const em = nameWidthEm(name);
    const size = fontSizeFor(em);
    const run = Math.min(MAX_RUN, em * size);
    const text = escapeXml(name);
    const { width, height, copies } = tileGeometry(run, size);
    // Each name carries a `textLength` and only its letter spacing is adjusted to it (the glyphs are never squeezed or stretched), so it
    // runs the length the geometry above was worked out for whatever font the OS gives it.
    const names = copies.map(
        ({ x, y }) => `<text transform="translate(${Math.round(x * 10) / 10} ${Math.round(y * 10) / 10}) rotate(${TILE_ANGLE})" textLength="${Math.round(run)}" lengthAdjust="spacing">${text}</text>`,
    );
    const a = Math.round(Math.min(1, Math.max(0, alpha)) * 1000) / 1000;
    return (
        `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">` +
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
