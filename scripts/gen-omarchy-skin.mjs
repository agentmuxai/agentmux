// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Omarchy skin's palette layer, generated from schema/omarchy-themes.json (a snapshot of omacom/omarchy's
// themes at a pinned commit; refresh it with scripts/update-omarchy-skin.mjs).
//
//   node scripts/gen-omarchy-skin.mjs           # write the stylesheet and the theme list
//   node scripts/gen-omarchy-skin.mjs --check   # fail if a committed file is not what the snapshot generates
//
// One block per palette, `[data-theme="omarchy-<name>"]`, written token by token from the map in
// docs/specs/SPEC_OMARCHY_THEMES_2026_12_04.md section 2(b). The shape layer (type, shadows, spacing) is the same for every
// palette and is written by hand in frontend/app/themes/omarchy/_skin.scss.
//
// Omarchy's palettes were not made for AgentMux's contrast rule (every status colour reads at 4.6:1 on the surfaces it
// is drawn on). For the text-bearing tokens only, a colour's OKLCH lightness is moved until it reads; the colour used for
// fills and borders is Omarchy's own. The moves are printed, so which palettes needed one is data.

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const ROOT = join(import.meta.dirname, "..");
const SNAPSHOT = join(ROOT, "schema/omarchy-themes.json");
const OUT_SCSS = join(ROOT, "frontend/app/themes/omarchy/_generated.scss");
const OUT_TS = join(ROOT, "frontend/app/themes/omarchy/omarchy-themes.ts");
const OUT_LICENSE = join(ROOT, "licenses/bundled/omarchy-themes.txt");

export const MIN_CONTRAST = 4.6;

// ---- colour maths -------------------------------------------------------------------------------------------------

export const hexToRgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
export const rgbToHex = (rgb) => `#${rgb.map((c) => Math.round(Math.max(0, Math.min(255, c))).toString(16).padStart(2, "0")).join("")}`;

const lin = (c) => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
};
const unlin = (v) => 255 * (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055);

export function luminance(rgb) {
    const [r, g, b] = rgb.map(lin);
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrast(a, b) {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
}

/** `top` at `alpha` over `under`. */
export const over = (top, under, alpha) => top.map((c, i) => c * alpha + under[i] * (1 - alpha));

function toOklch(rgb) {
    const [R, G, B] = rgb.map(lin);
    const l = Math.cbrt(0.4122214708 * R + 0.5363325363 * G + 0.0514459929 * B);
    const m = Math.cbrt(0.2119034982 * R + 0.6806995451 * G + 0.1073969566 * B);
    const s = Math.cbrt(0.0883024619 * R + 0.2817188376 * G + 0.6299787005 * B);
    const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    const a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    const b = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    return [L, Math.hypot(a, b), Math.atan2(b, a)];
}

function fromOklch([L, C, h]) {
    const a = C * Math.cos(h);
    const b = C * Math.sin(h);
    const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
    const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
    const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
    return [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ].map(unlin);
}

const inGamut = (rgb) => rgb.every((c) => c >= -0.5 && c <= 255.5);

/** The colour at lightness `L` with the same hue and as much of its chroma as fits in sRGB. */
function atLightness([, C, h], L) {
    for (let c = C; c >= 0; c -= 0.002) {
        const rgb = fromOklch([L, c, h]);
        if (inGamut(rgb)) return rgb.map((v) => Math.max(0, Math.min(255, v)));
    }
    return fromOklch([L, 0, h]).map((v) => Math.max(0, Math.min(255, v)));
}

/**
 * `hex` as text on every one of `surfaces` (RGB triples) and on its own 12% wash over each: itself when it already
 * reads at `MIN_CONTRAST`, else the same hue with its lightness moved away from the surfaces (up on a dark theme, down
 * on a light one) in small steps until it does. Returns `{ hex, moved }`.
 */
export function readable(hex, surfaces, light) {
    const base = hexToRgb(hex);
    const reads = (rgb) => surfaces.every((s) => contrast(rgb, s) >= MIN_CONTRAST && contrast(rgb, over(rgb, s, 0.12)) >= MIN_CONTRAST);
    if (reads(base)) return { hex, moved: false };
    const lch = toOklch(base);
    for (let step = 1; step <= 200; step++) {
        const L = light ? lch[0] - step * 0.005 : lch[0] + step * 0.005;
        if (L < 0 || L > 1) break;
        const rgb = atLightness(lch, L).map(Math.round);
        if (reads(rgb)) return { hex: rgbToHex(rgb), moved: true };
    }
    return { hex: light ? "#000000" : "#ffffff", moved: true };
}

/** Whichever of `candidates` has the best contrast with `bg`. */
const bestOn = (bg, candidates) => candidates.map(hexToRgb).sort((x, y) => contrast(y, bg) - contrast(x, bg)).map(rgbToHex)[0];

/** `hex` as a line or outline: itself when it reaches `bar` against every one of `surfaces`, else the same hue with its lightness moved away from them. */
export function outline(hex, surfaces, light, bar = 3.05) {
    const base = hexToRgb(hex);
    const reads = (rgb) => surfaces.every((s) => contrast(rgb, s) >= bar);
    if (reads(base)) return { hex, moved: false };
    const lch = toOklch(base);
    for (let step = 1; step <= 200; step++) {
        const L = light ? lch[0] - step * 0.005 : lch[0] + step * 0.005;
        if (L < 0 || L > 1) break;
        const rgb = atLightness(lch, L).map(Math.round);
        if (reads(rgb)) return { hex: rgbToHex(rgb), moved: true };
    }
    return { hex: light ? "#000000" : "#ffffff", moved: true };
}

/** How far apart two colours look: the distance in OKLab, times 100. */
export function apart(a, b) {
    const [x, y] = [toOklch(a), toOklch(b)];
    return 100 * Math.hypot(x[0] - y[0], x[1] * Math.cos(x[2]) - y[1] * Math.cos(y[2]), x[1] * Math.sin(x[2]) - y[1] * Math.sin(y[2]));
}

/**
 * `hex` moved the least that puts it at least `bar` from every one of `others`: its lightness moved a little each way and
 * its hue turned round the circle in steps of 20 degrees (a colour with almost no chroma gets some, so turning it means
 * something), the nearest candidate first.
 */
export function turnedApart(hex, others, bar = 9.5, also = () => true) {
    const rgb = hexToRgb(hex);
    if (others.every((o) => apart(rgb, o) >= bar) && also(rgb)) return { hex, moved: false };
    const [L, C, h] = toOklch(rgb);
    const candidates = [];
    for (const dL of [0, 0.04, -0.04, 0.08, -0.08, 0.12, -0.12, 0.18, -0.18, 0.25, -0.25, 0.32, -0.32]) {
        for (let step = 0; step < 18; step++) {
            for (const c of C < 0.03 ? [C, 0.09] : [C]) {
                const l = L + dL;
                if (l <= 0.05 || l >= 0.97) continue;
                candidates.push({ cost: Math.abs(dL) * 4 + Math.min(step, 18 - step) * 0.05 + (c !== C ? 0.2 : 0), L: l, c, h: h + (step * Math.PI) / 9 });
            }
        }
    }
    candidates.sort((x, y) => x.cost - y.cost);
    // The bar with a little margin first, then the bar itself.
    for (const margin of [bar, bar - 0.4]) {
        for (const cand of candidates) {
            const rgbOut = atLightness([cand.L, cand.c, cand.h], cand.L).map(Math.round);
            if (others.every((o) => apart(rgbOut, o) >= margin) && also(rgbOut)) return { hex: rgbToHex(rgbOut), moved: true };
        }
    }
    return { hex, moved: false };
}

/** `hex` at least `apartBar` from every one of `others` and `bar`:1 against every one of `surfaces`: turned and moved until both hold. */
export function settled(hex, others, surfaces, light, apartBar = 9.5, bar = 3.05) {
    let cur = hex;
    for (let i = 0; i < 6; i++) {
        const o = outline(cur, surfaces, light, bar);
        const t = turnedApart(o.hex, others, apartBar, (rgb) => surfaces.every((sf) => contrast(rgb, sf) >= bar));
        cur = t.hex;
        if (!o.moved && !t.moved) break;
    }
    return cur;
}

/** The Swarm's seat and model hues, as theme.scss derives them: from the base colours and the palette's own accent and bright yellow. */
const SEATS = ["foreman", "leader", "super", "specialist", "platform-tester", "analyst", "worker"];
const MODELS = ["fable", "opus", "sonnet", "haiku", "gpt", "gemini", "other"];

// ---- the palette layer --------------------------------------------------------------------------------------------

const rgba = (hex, a) => `rgba(${hexToRgb(hex).join(", ")}, ${a})`;
const solid = (hex) => `rgb(${hexToRgb(hex).join(", ")})`;

/** The theme ids and display names: `tokyo-night` is `omarchy-tokyo-night`, "Tokyo Night". */
export const themeId = (name) => `omarchy-${name}`;
export const themeLabel = (name) => name.split("-").map((w) => w[0].toUpperCase() + w.slice(1)).join(" ");

/** The tokens one palette sets, as `[name, value]` pairs in the order written, and the contrast moves it needed. */
export function tokensFor(name, p) {
    const light = p.mode === "light";
    const moves = [];
    const surfaces = [p.background, p.darker_background, p.lighter_background].map(hexToRgb);
    const text = (token, hex) => {
        const r = readable(hex, surfaces, light);
        if (r.moved) moves.push(`${token} ${hex} -> ${r.hex}`);
        return r.hex;
    };
    const menu = rgbToHex(over(hexToRgb(p.bright_foreground), hexToRgb(p.lighter_background), 0.07));
    // The text colours read on the menu's lifted surface too, not only on the three surfaces of the palette.
    // The main and secondary text also read on the selected row (the selection colour at its 90% over the background).
    const selectedRow = over(hexToRgb(p.selection), hexToRgb(p.background), 0.9);
    const textOnAll = (token, hex, extra = []) => {
        const r = readable(hex, [...surfaces, hexToRgb(menu), ...extra], light);
        if (r.moved) moves.push(`${token} ${hex} -> ${r.hex}`);
        return r.hex;
    };
    // It also reads on a search match's wash over the current row (the accent at 12%, then at 28%, over the background).
    const accentRgb = hexToRgb(p.accent);
    const currentMatch = over(accentRgb, over(accentRgb, hexToRgb(p.background), 0.12), 0.28);
    const mainText = textOnAll("--main-text-color", p.bright_foreground, [selectedRow, currentMatch]);
    // The secondary text is a step quieter than the main text: a palette whose two foregrounds are the same colour gets its
    // secondary from the main text laid 70% over the background, as far as it still reads.
    const secondaryBase = contrast(hexToRgb(p.bright_foreground), hexToRgb(p.foreground)) < 1.6
        ? rgbToHex(over(hexToRgb(p.bright_foreground), hexToRgb(p.background), 0.7))
        : p.foreground;
    const secondaryText = textOnAll("--secondary-text-color", secondaryBase, [selectedRow]);
    // Placeholders: the muted ink pulled toward the window background as far as it still reads at the floor on every
    // surface a field sits on, so a hint is quieter than typed text. A palette whose muted ink is already near the
    // floor keeps it (readable wins).
    const placeholderSurfaces = [...surfaces, hexToRgb(menu)];
    const placeholderReads = (rgb) => placeholderSurfaces.every((sf) => contrast(rgb, sf) >= MIN_CONTRAST);
    let placeholderText = secondaryText;
    for (let step = 50; step <= 100; step++) {
        const candHex = rgbToHex(over(hexToRgb(secondaryText), hexToRgb(p.background), step / 100));
        if (placeholderReads(hexToRgb(candHex))) {
            placeholderText = candHex;
            break;
        }
    }
    const greyText = textOnAll("--grey-text-color", p.dark_foreground);
    const errorText = text("--error-text-color", p.red);
    const link = text("--link-color", p.cyan);
    const accentFg = text("--accent-fg-color", p.accent);
    const onAccent = bestOn(hexToRgb(p.accent), [p.background, "#ffffff", "#000000"]);
    const onError = bestOn(hexToRgb(p.red), [p.background, "#ffffff", "#000000"]);
    // A row the search does not match is drawn at this opacity: the lowest 0.05 step, not below 0.5, at which the main text
    // keeps 4.5:1 on the window (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06 section 4.4).
    let searchDim = 1;
    for (let o = 50; o <= 100; o += 5) {
        if (contrast(over(hexToRgb(mainText), hexToRgb(p.background), o / 100), hexToRgb(p.background)) >= 4.5) {
            searchDim = o / 100;
            break;
        }
    }
    // CPU is the theme's accent; a green accent would put Mem's green beside it, so Mem takes the palette's cyan instead.
    const [ar, ag, ab] = hexToRgb(p.accent);
    const greenAccent = ag > ar + 20 && ag > ab + 40;
    const fg = p.foreground;
    const t = [
        ["--search-dim-opacity", searchDim],
        ["--main-bg-color", `rgba(${hexToRgb(p.background).join(", ")}, var(--window-opacity))`],
        ["--panel-bg-color", rgba(p.dark_background, 0.6)],
        ["--block-bg-color", rgba(p.darker_background, 0.7)],
        ["--block-bg-solid-color", p.darker_background],
        ["--modal-bg-color", p.lighter_background],
        ["--menu-bg-color", menu],
        ["--menu-edge-color", p.muted],
        ["--main-text-color", mainText],
        ["--secondary-text-color", secondaryText],
        ["--placeholder-text-color", placeholderText],
        ["--grey-text-color", greyText],
        ["--accent-color", p.accent],
        ...(greenAccent ? [["--sysinfo-mem-color", p.cyan]] : []),
        ["--accent-fg-color", accentFg],
        ["--accent-color-rgb", hexToRgb(p.accent).join(", ")],
        ["--accent-text-color", onAccent],
        ["--link-color", link],
        // Every edge is the menu's own: Omarchy's muted grey, solid, 1px (the right-click menu is the reference look). The
        // accent marks the focused part only (the pane ring).
        ["--border-color", p.muted],
        ["--form-element-border-color", p.muted],
        ["--keybinding-border-color", p.muted],
        // The menu's lifted surface, as a flat fill for the cards, inputs and hovered rows that were washes of the text colour.
        ["--tint-1", rgba(p.lighter_background, 0.35)],
        ["--tint-2", rgba(p.lighter_background, 0.5)],
        ["--tint-3", rgba(p.lighter_background, 0.65)],
        ["--tint-4", rgba(p.lighter_background, 0.8)],
        ["--hover-bg-color", rgba(p.accent, 0.08)],
        ["--highlight-bg-color", rgba(p.selection, 0.9)],
        ["--input-bg-color", rgba(p.lighter_background, 0.6)],
        ["--tab-strip-bg", rgba(p.darker_background, 0.5)],
        ["--status-bar-bg", rgba(p.darker_background, 0.85)],
        ["--error-color", p.red],
        ["--on-error-color", onError],
        ["--on-error-edge", luminance(hexToRgb(onError)) > 0.5 ? "#000" : "#fff"],
        ["--warning-color", p.yellow],
        ["--success-color", p.green],
        ["--error-text-color", errorText],
        ["--warning-text-color", text("--warning-text-color", p.yellow)],
        ["--success-text-color", text("--success-text-color", p.green)],
        ["--scrollbar-thumb-color", rgba(p.accent, 0.5)],
        ["--scrollbar-thumb-hover-color", rgba(p.accent, 0.7)],
        ["--term-background", p.background],
        ["--term-foreground", p.foreground],
        ["--term-black", p.background],
        ["--term-red", p.red],
        ["--term-green", p.green],
        ["--term-yellow", p.yellow],
        ["--term-blue", p.blue],
        ["--term-magenta", p.magenta],
        ["--term-cyan", p.cyan],
        ["--term-white", p.foreground],
        ["--term-bright-black", p.muted],
        ["--term-bright-red", p.bright_red],
        ["--term-bright-green", p.bright_green],
        ["--term-bright-yellow", p.bright_yellow],
        ["--term-bright-blue", p.bright_blue],
        ["--term-bright-magenta", p.bright_magenta],
        ["--term-bright-cyan", p.bright_cyan],
        ["--term-bright-white", p.bright_foreground],
    ];
    if (light) {
        t.push(["--remote-banner-bg", "#a61b1b"], ["--remote-banner-fg", "#fff"]);
    }
    // The danger row of a menu: the error text pulled toward the text colour, readable on the menu's surface and on the
    // error wash a hovered danger row gets.
    const menuRgb = hexToRgb(menu);
    const dangerBase = rgbToHex(over(hexToRgb(errorText), hexToRgb(mainText), 0.65));
    const danger = readable(dangerBase, [menuRgb, over(hexToRgb(p.red), menuRgb, 0.16)], light);
    if (danger.moved) moves.push(`--menu-danger-text-color ${dangerBase} -> ${danger.hex}`);
    t.push(["--menu-danger-text-color", danger.hex]);
    // Tags: the outlines of the tones and of the Swarm's seat and model hues read at 3:1 on the window, a card, a panel and
    // the selected row, and the hues in each set stay apart. The hues are theme.scss's own (the palette's accent and
    // bright yellow in two of them), turned only where this palette makes two meet.
    const winRgb = hexToRgb(p.background);
    const panelRgb = hexToRgb(p.lighter_background);
    const edgeSurfaces = [winRgb, over(panelRgb, winRgb, 0.35), panelRgb, over(hexToRgb(p.selection), winRgb, 0.9)];
    const edgeOf = (token, hex) => {
        const r = outline(hex, edgeSurfaces, light);
        if (r.moved) moves.push(`${token} ${hex} -> ${r.hex}`);
        return r.hex;
    };
    t.push(
        ["--success-edge", edgeOf("--success-edge", p.green)],
        ["--warning-edge", edgeOf("--warning-edge", p.yellow)],
        ["--error-edge", edgeOf("--error-edge", p.red)],
        ["--accent-edge", edgeOf("--accent-edge", p.accent)],
    );
    const attention = light ? "#c4009b" : "#ff2bd6";
    const hueBase = {
        "seat-foreman": "#fda7fd", "seat-leader": p.accent, "seat-super": attention, "seat-specialist": "#ef476f", "seat-platform-tester": p.bright_yellow,
        "seat-analyst": "#9b6ce0", "seat-worker": "#58c142",
        "model-fable": "#fda7fd", "model-opus": "#ffa24e", "model-sonnet": "#497bf8", "model-haiku": "#dbde52",
        "model-gpt": "#58c142", "model-gemini": "#aa67ff", "model-other": secondaryText,
    };
    for (const set of [SEATS.map((n) => `seat-${n}`), MODELS.map((n) => `model-${n}`)]) {
        const placed = [];
        for (const hue of set) {
            const r = turnedApart(hueBase[hue], placed);
            if (r.moved) {
                moves.push(`--${hue} ${hueBase[hue]} -> ${r.hex}`);
                t.push([`--${hue}`, r.hex]);
            }
            placed.push(hexToRgb(r.hex));
            const edge0 = rgbToHex(over(hexToRgb(r.hex), hexToRgb(mainText), light ? 0.4 : 0.6));
            t.push([`--${hue}-edge`, edgeOf(`--${hue}-edge`, edge0)]);
        }
    }
    // The Kanban's eight stage colours: 3:1 on the window and at least 9 apart from each other in OKLab, as theme.scss
    // derives them from the palette's own colours (and the base info and attention colours).
    const stageBase = [
        ["backlog", secondaryText], ["research", p.cyan], ["specd", "#9b6ce0"], ["progress", p.magenta],
        ["needs", attention], ["review", p.yellow], ["merged", p.green], ["released", p.blue],
    ];
    const stagePlaced = [];
    for (const [stage, hex] of stageBase) {
        const out = settled(hex, stagePlaced, [winRgb], light);
        if (out !== hex) moves.push(`--kanban-stage-${stage} ${hex} -> ${out}`);
        stagePlaced.push(hexToRgb(out));
        t.push([`--kanban-stage-${stage}`, out]);
    }
    // The Tailwind sync tokens: unchanged, they read the tokens above.
    const sync = [
        ["--color-background", "var(--main-bg-color)"],
        ["--color-foreground", "var(--main-text-color)"],
        ["--color-primary", "var(--main-text-color)"],
        ["--color-muted-foreground", "var(--secondary-text-color)"],
        ["--color-secondary", "var(--secondary-text-color)"],
        ["--color-muted", "var(--grey-text-color)"],
        ["--color-accent-400", "var(--accent-color)"],
        ["--color-error", "var(--error-color)"],
        ["--color-warning", "var(--warning-color)"],
        ["--color-success", "var(--success-color)"],
        ["--color-panel", "var(--panel-bg-color)"],
        ["--color-hover", "var(--hover-bg-color)"],
        ["--color-hoverbg", "var(--hover-bg-color)"],
        ["--color-highlightbg", "var(--highlight-bg-color)"],
        ["--color-border", "var(--border-color)"],
        ["--color-modalbg", "var(--modal-bg-color)"],
    ];
    // The five process kinds are 3:1 on the window and at least 9 apart from each other in OKLab.
    const kindPlaced = [];
    const kinds = [
        ["agents", p.magenta],
        ["agentmux", p.cyan],
        ["shells", p.green],
        ["builds", p.yellow],
        ["runtimes", p.blue],
    ].map(([kind, hex]) => {
        const out = settled(hex, kindPlaced, [winRgb], light);
        if (out !== hex) moves.push(`--process-kind-${kind} ${hex} -> ${out}`);
        kindPlaced.push(hexToRgb(out));
        return [`--process-kind-${kind}`, out];
    });
    return { tokens: [...t, ...sync, ...kinds], moves, name };
}

// ---- the JavaScript token table (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.4) ---------------------------------------

/** The `--term-*` tokens the terminal builds its xterm theme from (`frontend/app/view/term/termutil.ts`). */
export const TERM_TOKENS = [
    "--term-black",
    "--term-red",
    "--term-green",
    "--term-yellow",
    "--term-blue",
    "--term-magenta",
    "--term-cyan",
    "--term-white",
    "--term-bright-black",
    "--term-bright-red",
    "--term-bright-green",
    "--term-bright-yellow",
    "--term-bright-blue",
    "--term-bright-magenta",
    "--term-bright-cyan",
    "--term-bright-white",
    "--term-gray",
    "--term-cmdtext",
    "--term-foreground",
    "--term-background",
    "--term-selection-background",
    "--term-cursor-accent",
];

/** The tokens the widget bridge hands a widget (`frontend/app/block/widget-bridge.ts`). */
export const WIDGET_TOKENS = [
    "--main-bg-color",
    "--main-text-color",
    "--secondary-text-color",
    "--accent-color",
    "--border-color",
    "--elevated-bg-color",
    "--tertiary-text-color",
    "--info-color",
    "--error-color",
    "--warning-color",
    "--success-color",
    "--font-sans",
    "--font-mono",
    "--radius-md",
];

/** Other tokens the JS theme consumers read (the watermark's surface, the Sysinfo canvases' colours and the window opacity). */
export const EXTRA_TOKENS = [
    "--grey-text-color",
    "--sysinfo-cpu-color",
    "--sysinfo-mem-color",
    "--sysinfo-in-color",
    "--sysinfo-out-color",
    "--sysinfo-net-color",
    "--window-opacity",
];

/** Every token in the table: the token list plus the transcript palette's ANSI, syntax and file-icon tokens. */
export function jsThemeTokens() {
    const mapped = JSON.parse(readFileSync(join(ROOT, "frontend/app/backdrop/mapped-tokens.json"), "utf8"));
    return [...new Set([...mapped.ansi, ...mapped.syntax, ...mapped.glyphs, ...TERM_TOKENS, ...WIDGET_TOKENS, ...EXTRA_TOKENS])].sort();
}

/** One top-level SCSS rule's custom-property declarations: its selector line through the next line holding only `}`. */
function blockDeclarations(scss, selector) {
    const lines = scss.split(/\r?\n/);
    const start = lines.findIndex((l) => l.trim().startsWith(selector) && l.includes("{"));
    if (start < 0) return {};
    const out = {};
    for (let i = start + 1; i < lines.length; i++) {
        const line = lines[i];
        if (/^\}\s*$/.test(line)) break;
        for (const m of line.matchAll(/^\s*(--[a-z0-9-]+)\s*:\s*([^;]+);/g)) out[m[1]] = m[2].trim();
    }
    return out;
}

/** Replaces `var(--name)` with the combined rule's value (its fallback when unset), leaving `--window-opacity` for runtime. */
function expandVars(value, combined, depth = 0) {
    if (depth > 8) return value;
    return value.replace(/var\(\s*(--[a-z0-9-]+)\s*(?:,\s*([^)]+))?\)/gi, (match, name, fallback) => {
        if (name === "--window-opacity") return match;
        const v = combined[name];
        if (v !== undefined) return expandVars(v, combined, depth + 1);
        if (fallback !== undefined) return expandVars(fallback.trim(), combined, depth + 1);
        return match;
    });
}

/** The `:root` base, the light-polarity block and the Omarchy skin's tokens, read from the stylesheets they live in. */
function cascadeDeclarations() {
    const themeScss = readFileSync(join(ROOT, "frontend/app/theme.scss"), "utf8");
    const skinScss = readFileSync(join(ROOT, "frontend/app/themes/omarchy/_skin.scss"), "utf8");
    return {
        base: blockDeclarations(themeScss, ":root {"),
        light: blockDeclarations(themeScss, '[data-theme-polarity="light"] {'),
        skin: blockDeclarations(skinScss, ':root[data-skin="omarchy"] {'),
    };
}

/** The tokens one bundled theme gives the JS consumers, after the cascade (base, light block, palette, skin). */
function jsTokensFor(paletteTokens, light, cascade, names) {
    const combined = { ...cascade.base, ...(light ? cascade.light : {}), ...Object.fromEntries(paletteTokens), ...cascade.skin };
    const out = {};
    for (const name of names) {
        const raw = combined[name];
        if (raw !== undefined) out[name] = expandVars(raw, combined);
    }
    return out;
}

export function render(snapshot) {
    const names = Object.keys(snapshot.themes).sort();
    const cascade = cascadeDeclarations();
    const tokenNames = jsThemeTokens();
    const head = [
        "// Copyright 2026, AgentMux Corp.",
        "// SPDX-License-Identifier: Apache-2.0",
        "//",
        "// GENERATED by scripts/gen-omarchy-skin.mjs from schema/omarchy-themes.json: do not edit by hand.",
        `// Palettes: ${snapshot.source} (branch ${snapshot.branch}) at commit ${snapshot.commit}, MIT licence,`,
        `// ${snapshot.license.split("\n")[0]}. The notice is licenses/bundled/omarchy-themes.txt (in THIRD_PARTY_NOTICES.txt of every package); the palettes follow the licences of the projects they come from.`,
        "",
    ];
    const moved = [];
    const tokenTables = [];
    const themeTokenTables = {};
    let scss = head.join("\n");
    for (const name of names) {
        const { tokens, moves } = tokensFor(name, snapshot.themes[name]);
        if (moves.length) moved.push(`${name}: ${moves.join("; ")}`);
        scss += `\n[data-theme="${themeId(name)}"] {\n${tokens.map(([k, v]) => `    ${k}: ${v};`).join("\n")}\n}\n`;
        const jsTokens = jsTokensFor(tokens, snapshot.themes[name].mode === "light", cascade, tokenNames);
        themeTokenTables[themeId(name)] = jsTokens;
        tokenTables.push(
            `    ${JSON.stringify(themeId(name))}: {\n${Object.entries(jsTokens)
                .map(([k, v]) => `        ${JSON.stringify(k)}: ${JSON.stringify(v)},`)
                .join("\n")}\n    },`
        );
    }
    const entries = names.map((n) => `    { id: "${themeId(n)}", label: "${themeLabel(n)}", light: ${snapshot.themes[n].mode === "light"} },`);
    const ts = [
        "// Copyright 2026, AgentMux Corp.",
        "// SPDX-License-Identifier: Apache-2.0",
        "//",
        "// @generated by scripts/gen-omarchy-skin.mjs from schema/omarchy-themes.json: do not edit by hand.",
        `// Omarchy palettes at ${snapshot.source} commit ${snapshot.commit}.`,
        "",
        "export const OMARCHY_COMMIT = " + JSON.stringify(snapshot.commit) + ";",
        "",
        "/** The Omarchy palettes, the same list the stylesheet has a block for. `light` palettes set the light polarity. */",
        "export const OMARCHY_THEMES: ReadonlyArray<{ id: string; label: string; light: boolean }> = [",
        ...entries,
        "];",
        "",
        "/**",
        " * The tokens the app's JavaScript theme consumers read (terminals, backdrops, widgets, canvases, diagrams): each",
        " * palette's own declarations over the `:root` base, light-polarity block and Omarchy skin cascade, read once per",
        " * theme from this table instead of with getComputedStyle (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.4).",
        " */",
        "export const OMARCHY_THEME_TOKENS: Readonly<Record<string, Readonly<Record<string, string>>>> = {",
        ...tokenTables,
        "};",
        "",
    ].join("\n");
    const licence = [
        `Omarchy theme palettes (the Omarchy theme; ${snapshot.source} at commit ${snapshot.commit})`,
        `https://github.com/${snapshot.source}`,
        "",
        snapshot.license,
        "",
        "The palettes inside Omarchy's themes come from other projects (Catppuccin, Tokyo Night, Gruvbox, Nord, Rose Pine, Kanagawa, Everforest, Flexoki and others) and follow their own licences.",
        "",
    ].join("\n");
    return { scss, ts, licence, moved, themeTokens: themeTokenTables };
}

function main() {
    const snapshot = JSON.parse(readFileSync(SNAPSHOT, "utf8"));
    const { scss, ts, licence, moved } = render(snapshot);
    if (process.argv.includes("--check")) {
        const stale = [[OUT_SCSS, scss], [OUT_TS, ts], [OUT_LICENSE, licence]].filter(([f, want]) => {
            try {
                return readFileSync(f, "utf8") !== want;
            } catch {
                return true;
            }
        });
        if (stale.length) {
            console.error(`stale: ${stale.map(([f]) => f).join(", ")}; run: node scripts/gen-omarchy-skin.mjs`);
            process.exit(1);
        }
        return;
    }
    writeFileSync(OUT_SCSS, scss);
    writeFileSync(OUT_TS, ts);
    writeFileSync(OUT_LICENSE, licence);
    console.log(`wrote ${Object.keys(snapshot.themes).length} palettes; ${moved.length} needed a contrast move:`);
    for (const m of moved) console.log(`  ${m}`);
}

if (process.argv[1] === import.meta.filename) main();
