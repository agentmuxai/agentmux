// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Refresh schema/omarchy-themes.json, the vendored snapshot of Omarchy's palettes, from a commit of omacom/omarchy.
//
//   node scripts/update-omarchy-skin.mjs <commit>        # write the snapshot, print the themes that changed
//   node scripts/update-omarchy-skin.mjs <commit> --dry  # print what would change, write nothing
//   node scripts/update-omarchy-skin.mjs <commit> --check  # as --dry, and exit 1 when a palette differs (the weekly watch)
//
// It reads `themes/<name>/colors.toml` at that commit, checks that every palette has the 24 keys and every colour is
// `#rrggbb`, and refuses the whole update otherwise. Then run `node scripts/gen-omarchy-skin.mjs` to regenerate the
// stylesheet and the theme list from the snapshot.

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const ROOT = join(import.meta.dirname, "..");
export const SNAPSHOT = join(ROOT, "schema/omarchy-themes.json");
export const REPO = "omacom/omarchy";
export const BRANCH = "quattro";

/** The keys every palette must have, in the order the snapshot writes them. */
export const COLOUR_KEYS = [
    "background",
    "dark_background",
    "darker_background",
    "lighter_background",
    "foreground",
    "dark_foreground",
    "light_foreground",
    "bright_foreground",
    "accent",
    "selection",
    "muted",
    "red",
    "yellow",
    "green",
    "cyan",
    "blue",
    "magenta",
    "bright_red",
    "bright_yellow",
    "bright_green",
    "bright_cyan",
    "bright_blue",
    "bright_magenta",
];

/** `key = "value"` lines of a colors.toml, as an object. Anything else (blank lines, comments, tables) is skipped. */
export function parseColorsToml(text) {
    const out = {};
    for (const line of text.split(/\r?\n/)) {
        const m = line.match(/^\s*([a-z_]+)\s*=\s*"([^"]*)"\s*(?:#.*)?$/);
        if (m) out[m[1]] = m[2];
    }
    return out;
}

/** A palette reduced to the keys the skin uses; throws naming the theme when one is missing or is not `#rrggbb`. */
export function palette(name, toml) {
    const mode = toml.mode;
    if (mode !== "dark" && mode !== "light") throw new Error(`${name}: mode is "${mode}", not dark or light`);
    const out = { mode };
    for (const k of COLOUR_KEYS) {
        const v = toml[k];
        if (!/^#[0-9a-fA-F]{6}$/.test(v ?? "")) throw new Error(`${name}: ${k} is ${v === undefined ? "missing" : `"${v}"`}, not #rrggbb`);
        out[k] = v.toLowerCase();
    }
    return out;
}

async function get(url, json) {
    const res = await fetch(url, { headers: { "user-agent": "agentmux-update-omarchy-skin" } });
    if (!res.ok) throw new Error(`${url}: ${res.status}`);
    return json ? res.json() : res.text();
}

async function main() {
    const [commit, flag] = process.argv.slice(2);
    if (!/^[0-9a-f]{40}$/.test(commit ?? "")) {
        console.error("usage: node scripts/update-omarchy-skin.mjs <full 40-digit commit of omacom/omarchy> [--dry|--check]");
        process.exit(2);
    }
    const dirs = (await get(`https://api.github.com/repos/${REPO}/contents/themes?ref=${commit}`, true)).filter((e) => e.type === "dir").map((e) => e.name).sort();
    const themes = {};
    for (const name of dirs) {
        const text = await get(`https://raw.githubusercontent.com/${REPO}/${commit}/themes/${name}/colors.toml`, false);
        themes[name] = palette(name, parseColorsToml(text));
    }
    const license = await get(`https://raw.githubusercontent.com/${REPO}/${commit}/LICENSE`, false);
    const next = { source: REPO, branch: BRANCH, commit, license: license.trim(), themes };

    let before = { themes: {} };
    try {
        before = JSON.parse(readFileSync(SNAPSHOT, "utf8"));
    } catch {}
    const changed = Object.keys({ ...before.themes, ...themes }).filter((n) => JSON.stringify(before.themes[n]) !== JSON.stringify(themes[n]));
    console.log(`${dirs.length} palettes at ${commit}; changed since ${before.commit ?? "(none)"}: ${changed.length ? changed.join(", ") : "none"}`);
    if (flag === "--check" && changed.length) process.exitCode = 1;
    if (flag !== "--dry" && flag !== "--check") {
        writeFileSync(SNAPSHOT, `${JSON.stringify(next, null, 2)}\n`);
        console.log(`wrote ${SNAPSHOT}; now run: node scripts/gen-omarchy-skin.mjs`);
    }
}

if (import.meta.url === `file:///${process.argv[1]?.replace(/\\/g, "/")}` || process.argv[1] === import.meta.filename) await main();
