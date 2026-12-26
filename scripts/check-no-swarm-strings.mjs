#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-no-swarm-strings.mjs: the pane once called Swarm is Fleet, so no text a person reads says "Swarm"
// (docs/specs/SPEC_SWARM_PANE_RENAMED_FLEET_2026_12_21.md §6).
//
// It reads the English strings, the widget bar's labels, the settings schema's headings and descriptions, and what
// agents read: the MCP tool descriptions (through the tool-list snapshot, which a Rust test keeps equal to the
// schemas), Operator Config, the web demo's labels, and the README. What is still written with the old name on purpose
// (a stored key, a cited document, a header field) is in scripts/swarm-allowlist.json, each entry with a reason.
//
// Usage: node scripts/check-no-swarm-strings.mjs

import { readFileSync } from "node:fs";
import { isMain } from "./lib/is-main.mjs";

const LOCALE = "frontend/app/i18n/locales/en.json";
const WIDGETS = "crates/srv-core/src/config/widgets.json";
const SCHEMA = "schema/settings.json";
const TOOLS = "crates/mcp/src/tests/tool_list.snapshot.json";
const CONFIG = "crates/srv-core/operator-config-seed.json";
const ALLOWLIST = "scripts/swarm-allowlist.json";
const README = "README.md";
// The web demo's tour and widget bar are code, not JSON: their labels are read out of the source.
const DEMO = ["frontend/demo-host/tour.ts", "frontend/demo-host/transport/seed.ts"];

/** Every string under `node` whose key `wanted` accepts, as `[path, text]`. Keys themselves are not text. */
export function strings(node, wanted = () => true, path = "") {
    if (typeof node === "string") return wanted(path.slice(path.lastIndexOf(".") + 1)) ? [[path, node]] : [];
    if (node === null || typeof node !== "object") return [];
    return Object.entries(node).flatMap(([key, value]) => strings(value, wanted, path ? `${path}.${key}` : key));
}

/** The `label: "..."` and widget `entry("view", "...")` texts in a demo source file, as `[text, text]`. */
export function demoLabels(source) {
    return [...source.matchAll(/(?:\blabel:|\bentry\("[^"]*",)\s*"([^"]*)"/g)].map((m) => [m[1], m[1]]);
}

/** Every line of a Markdown file, as `["line N", text]`: all of it is what a person reads. */
export function lines(source) {
    return source.split("\n").map((text, i) => [`line ${i + 1}`, text]);
}

/** The paths of the strings that still say "Swarm" once what the allow-list names is taken out. */
export function offenders(entries, allowlist) {
    const allowed = allowlist.map((a) => new RegExp(a.pattern, "g"));
    return entries
        .filter(([, text]) => /swarm/i.test(allowed.reduce((rest, pattern) => rest.replace(pattern, ""), text)))
        .map(([path]) => path);
}

function main() {
    const read = (file) => JSON.parse(readFileSync(file, "utf8"));
    const allowlist = read(ALLOWLIST);
    const shown = {
        [LOCALE]: strings(read(LOCALE)),
        [WIDGETS]: strings(read(WIDGETS), (key) => key === "label" || key === "description"),
        [SCHEMA]: strings(read(SCHEMA), (key) => key === "description" || key === "x-section"),
        [TOOLS]: strings(read(TOOLS), (key) => key === "description"),
        [CONFIG]: strings(read(CONFIG), (key) => key === "name" || key === "instructions"),
        [README]: lines(readFileSync(README, "utf8")),
        ...Object.fromEntries(DEMO.map((file) => [file, demoLabels(readFileSync(file, "utf8"))])),
    };
    let failed = 0;
    for (const [file, entries] of Object.entries(shown)) {
        // A pattern that stops matching anything would pass silently.
        if (entries.length === 0) {
            console.error(`FAIL ${file}: no text found, so nothing was checked`);
            failed++;
        }
        for (const path of offenders(entries, allowlist)) {
            console.error(`FAIL ${file}: ${path} says "Swarm"`);
            failed++;
        }
    }
    if (failed) {
        console.error(`The pane is called Fleet. Text that must keep the old name goes in ${ALLOWLIST}, with a reason.`);
        return 1;
    }
    console.log("no text a person reads says Swarm.");
    return 0;
}

if (isMain(import.meta.url)) process.exit(main());
