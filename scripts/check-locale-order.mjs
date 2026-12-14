#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-locale-order.mjs — one stable key order for locale files (wish#29).
//
// Every PR that adds a translation key appends it at the end of the file, so two PRs that add keys conflict. Keys
// sort case-sensitively by their own text, compared by code unit: never `localeCompare`, whose answer depends on
// the runner's locale. Nested objects are checked and sorted too; array order is content and is left alone.
//
//   node scripts/check-locale-order.mjs [file]            report the first out-of-order key; exit 0
//   node scripts/check-locale-order.mjs [file] --check    exit 1 while any key is out of order
//   node scripts/check-locale-order.mjs [file] --fix      rewrite the file in key order
//
// The default file is frontend/app/i18n/locales/en.json. CI and the preflight gates run the report form until the
// one-time re-sort lands: the re-sort makes every open PR that touches the file conflict once, so it is its own PR
// and only then does the gate become `--check`.

import { readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

import { isMain } from "./lib/is-main.mjs";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
export const DEFAULT_FILE = join(ROOT, "frontend/app/i18n/locales/en.json");

/** The one order: case-sensitive by key, by code unit. */
export function compareKeys(a, b) {
    return a < b ? -1 : a > b ? 1 : 0;
}

/**
 * The first key, in file order, that sorts before its predecessor: `{ at, key, previous }`, or null when the keys
 * are in order.
 */
export function firstOutOfOrder(keys) {
    for (let i = 1; i < keys.length; i++) {
        if (compareKeys(keys[i - 1], keys[i]) > 0) return { at: i, key: keys[i], previous: keys[i - 1] };
    }
    return null;
}

/** Every object in `value` whose keys are out of order, as `{ path, at, key, previous }` (`path` is "" for the root). */
export function outOfOrder(value, path = "") {
    const found = [];
    if (Array.isArray(value)) {
        value.forEach((item, i) => found.push(...outOfOrder(item, `${path}[${i}]`)));
        return found;
    }
    if (value === null || typeof value !== "object") return found;
    const keys = Object.keys(value);
    const bad = firstOutOfOrder(keys);
    if (bad) found.push({ path, ...bad });
    for (const key of keys) found.push(...outOfOrder(value[key], path ? `${path}.${key}` : key));
    return found;
}

/** A copy of `value` with every object's keys in the one order; arrays keep theirs. */
export function sorted(value) {
    if (Array.isArray(value)) return value.map(sorted);
    if (value === null || typeof value !== "object") return value;
    const out = {};
    for (const key of Object.keys(value).sort(compareKeys)) out[key] = sorted(value[key]);
    return out;
}

/** The indentation the file already writes (its first indented line), else four spaces. */
function indentOf(text) {
    const m = /^([ \t]+)\S/m.exec(text);
    return m ? m[1] : "    ";
}

export function main(argv = process.argv.slice(2)) {
    const check = argv.includes("--check");
    const fix = argv.includes("--fix");
    const file = argv.find((a) => !a.startsWith("--")) ?? DEFAULT_FILE;
    const where = relative(ROOT, file) || file;
    const text = readFileSync(file, "utf8");
    const data = JSON.parse(text);
    if (fix) {
        writeFileSync(file, JSON.stringify(sorted(data), null, indentOf(text)) + (text.endsWith("\n") ? "\n" : ""));
        console.log(`check-locale-order: rewrote ${where} in key order`);
        return 0;
    }
    const found = outOfOrder(data);
    if (found.length === 0) {
        console.log(`check-locale-order: ${where} is in key order`);
        return 0;
    }
    const first = found[0];
    const at = first.path ? ` (at "${first.path}")` : "";
    console.log(
        `check-locale-order: ${where} has ${found.length} place${found.length === 1 ? "" : "s"} out of key order; ` +
            `first: "${first.key}" sorts before "${first.previous}"${at}`
    );
    return check ? 1 : 0;
}

if (isMain(import.meta.url)) process.exit(main());
