// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Generates themed variants of the vendored third-party art in `third_party/`
 * (see `third_party/art-provenance.json` for sources, licences and pieces).
 *
 * HwN Design originals keep their own palette; each palette colour is mapped
 * by tone family (the upstream `tones`/`gradients` groups in
 * `third_party/hwn-design/palette.json`) to an AgentMux theme role, expressed
 * as a CSS `var()` or a `color-mix()` of two roles, so one generated file
 * follows every theme and no face is recoloured on its own. useAnimations
 * statics are normalised to `currentColor`. Geometry is never changed.
 *
 * Run `node scripts/gen-art-assets.mjs` to regenerate, or `--check` to fail
 * when a generated file differs from what the originals and this script
 * produce (the art test exercises the same transforms).
 */

import { readdirSync, readFileSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const SURFACE = "var(--main-bg-color)";
const INK = "var(--main-text-color)";
const ACCENT = "var(--accent-color)";
const MUTED = "var(--secondary-text-color)";
const WARN = "var(--warning-color)";
const OK = "var(--success-color)";

/** `pct` of `role` mixed into `base`, as the tonal steps of a palette family. */
const mix = (role, pct, base = SURFACE) => `color-mix(in srgb, ${role} ${pct}%, ${base})`;

/**
 * HwN palette hex (lowercase) to theme-role expression. Families follow the
 * upstream palette: white/metal are near-surface, lav/deep/purple climb the
 * accent, ink/night fall toward the text colour, green and red keep their
 * success/warning meaning.
 */
export const HWN_TONES = {
    // white and metal: surface family
    "#ffffff": SURFACE,
    "#f6f3ff": mix(ACCENT, 4),
    "#f3f0ff": mix(ACCENT, 6),
    "#ece8fb": mix(ACCENT, 8),
    "#efecff": mix(ACCENT, 5),
    "#dcd5f7": mix(ACCENT, 14),
    "#d9d3f4": mix(ACCENT, 16),
    "#c3bbea": mix(ACCENT, 26),
    "#c9c1ee": mix(ACCENT, 30),
    // lav and screen tones: light accent
    "#efebff": mix(ACCENT, 10),
    "#ece7ff": mix(ACCENT, 9),
    "#e3ddfd": mix(ACCENT, 22),
    "#d8d0fb": mix(ACCENT, 18),
    "#cbc1f8": mix(ACCENT, 34),
    "#cfc5fa": mix(ACCENT, 32),
    "#c7bcf8": mix(ACCENT, 38),
    "#b3a6f2": mix(ACCENT, 48),
    "#b8b0ff": mix(ACCENT, 52),
    // deep and purple: accent itself, shaded toward ink at the dark end
    "#b7aaf6": mix(ACCENT, 55),
    "#a796ff": mix(ACCENT, 62),
    "#9d8ef0": mix(ACCENT, 68),
    "#7a66f2": mix(ACCENT, 72),
    "#9b86ff": mix(ACCENT, 84),
    "#8b77ff": mix(ACCENT, 88),
    "#6d58f0": mix(ACCENT, 92),
    "#8574e6": mix(ACCENT, 80),
    "#7461f0": mix(ACCENT, 96),
    "#5d4ad8": ACCENT,
    "#5b4ddb": mix(ACCENT, 90),
    // ink and night families: accent falling to the text colour
    "#4f3fc9": mix(ACCENT, 70, INK),
    "#4433b8": mix(ACCENT, 65, INK),
    "#4033ad": mix(ACCENT, 55, INK),
    "#342992": mix(ACCENT, 40, INK),
    "#4a3f93": mix(INK, 45, ACCENT),
    "#3b3175": mix(INK, 60, ACCENT),
    "#2f2763": mix(INK, 70, ACCENT),
    "#2c255b": mix(INK, 75, ACCENT),
    "#2a2358": mix(INK, 80, ACCENT),
    "#221c48": mix(INK, 88, ACCENT),
    "#1d1842": mix(INK, 92, ACCENT),
    "#1a1538": mix(INK, 95, ACCENT),
    // upstream ui greys, when a piece uses them
    "#17172b": mix(INK, 95, ACCENT),
    "#14112b": mix(INK, 97, ACCENT),
    "#2c2c3f": mix(INK, 80, ACCENT),
    "#6b6b80": MUTED,
    "#e6e4f0": mix(ACCENT, 12),
    "#ece9ff": mix(ACCENT, 8),
    "#f8f7fd": mix(ACCENT, 3),
    // green and red keep their meaning
    "#7ff2c9": mix(OK, 55),
    "#2ee6a8": OK,
    "#1fc48e": mix(OK, 80, INK),
    "#ff8aa0": mix(WARN, 55),
    "#ff7a93": mix(WARN, 70),
    "#ff4d6d": WARN,
    "#e23a5c": mix(WARN, 80, INK),
};

/** Every palette colour the mapping knows, longest hex first for safe replacement. */
const HWN_HEXES = Object.keys(HWN_TONES);

const hexPattern = (hex) => new RegExp(hex, "gi");

/** The HwN variant of one SVG: every mapped palette colour becomes its theme-role expression. */
export function transformHwn(svg) {
    let out = svg;
    for (const hex of HWN_HEXES) out = out.replace(hexPattern(hex), HWN_TONES[hex]);
    return out;
}

/**
 * The useAnimations variant of one SVG: black strokes and fills become
 * `currentColor`, and the root element's inline sizing style (an animation
 * export's `width: 100%; height: 100%`) is dropped so a stylesheet owns the
 * rendered size. Inner elements keep their styles; they carry geometry.
 */
export function transformUseAnimations(svg) {
    return svg
        .replace(/rgb\(\s*0\s*,\s*0\s*,\s*0\s*\)/gi, "currentColor")
        .replace(/#000000\b/gi, "currentColor")
        .replace(/#000(?![0-9a-f])/gi, "currentColor")
        .replace(/(<svg\b[^>]*?)\s+style="[^"]*"/i, "$1");
}

/** The generated-file header naming the original this variant came from. */
function headerFor(sourceId, originalName) {
    return `<!-- Generated by scripts/gen-art-assets.mjs from third_party/${sourceId}/originals/${originalName}. Do not edit; change the original or the script and regenerate. -->\n`;
}

/** Every generated file the pipeline owns: output path relative to repo root, and its content. */
export function plannedOutputs(root) {
    const sets = [
        { id: "hwn-design", transform: transformHwn },
        { id: "useanimations", transform: transformUseAnimations },
    ];
    const planned = new Map();
    for (const set of sets) {
        const originalsDir = join(root, "third_party", set.id, "originals");
        for (const name of readdirSync(originalsDir).filter((n) => n.endsWith(".svg")).sort()) {
            const original = readFileSync(join(originalsDir, name), "utf8");
            const body = set.transform(original);
            planned.set(join("frontend/app/view/art", set.id === "hwn-design" ? "hwn" : "use-animations", name), headerFor(set.id, name) + body);
        }
    }
    return planned;
}

function main() {
    const root = join(dirname(fileURLToPath(import.meta.url)), "..");
    const checkOnly = process.argv.includes("--check");
    const planned = plannedOutputs(root);
    const stale = [];
    for (const [rel, content] of planned) {
        const target = join(root, rel);
        if (checkOnly) {
            if (!existsSync(target) || readFileSync(target, "utf8") !== content) stale.push(rel);
        } else {
            mkdirSync(dirname(target), { recursive: true });
            writeFileSync(target, content);
        }
    }
    if (checkOnly && stale.length > 0) {
        console.error(`gen-art-assets: ${stale.length} generated file(s) stale or missing:\n${stale.join("\n")}`);
        console.error("Run: node scripts/gen-art-assets.mjs");
        process.exit(1);
    }
    console.log(checkOnly ? `gen-art-assets: ${planned.size} generated files up to date.` : `gen-art-assets: wrote ${planned.size} files.`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
