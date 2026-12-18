#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-instant-path.mjs — the palette's open and keystroke path does nothing before the paint that needs the layout,
// the host or srv. Layer (a) of the guard in docs/reports/REPORT_COMMAND_PALETTE_INSTANT_AUDIT_2026_11_28.md §4.3.
//
//   node scripts/check-instant-path.mjs
//
// Scans the files of the palette's before-paint path for a layout read, an await, a host or srv call or a fuzzy-index
// build. What sits inside an `afterPaint( ... )` call runs after the frame is drawn and is not looked at. A line can opt
// out with `instant-path: allow <why>` on it or on the line above, for the one read a key needs (the selected row's place).

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/** The files of the before-paint path, repo-relative. A new file of that path is added here. */
export const FILES = [
    "frontend/app/store/open-command-palette.ts",
    "frontend/app/modals/command-palette.tsx",
    "frontend/app/modals/command-palette-search.ts",
    "frontend/app/modals/palette-groups.ts",
    "frontend/app/modals/palette-row.tsx",
    "frontend/app/modals/palette-agent-entries.ts",
    // The pane controls (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md §3): their steps are afterControlPaint(...) calls.
    "frontend/layout/lib/controls/controlPath.ts",
    "frontend/layout/lib/controls/paneControls.ts",
    // The theme click (docs/specs/SPEC_INSTANT_THEME_SWITCH_2026_12_10.md §7): phase A writes the attributes and queues phase B; nothing reads, awaits or calls the host before the paint.
    "frontend/app/store/window-appearance.ts",
    "frontend/app/window/logo-menu-state.ts",
    "frontend/app/themes/theme-token-scope.ts",
];

/** What must not run before the paint, with how it reads in the report. */
export const FORBIDDEN = [
    [/\bawait\b/, "an await"],
    [/\bRpcApi\./, "a srv call"],
    [/\binvokeCommand\b/, "a host call"],
    [/\bfetch\(/, "a network call"],
    [/\bgetBoundingClientRect\b/, "a layout read"],
    [/\bgetComputedStyle\b/, "a layout read"],
    [/\.(?:offsetWidth|offsetHeight|clientWidth|clientHeight|scrollWidth|scrollHeight)\b/, "a layout read"],
    [/\bscrollIntoView\b/, "a layout read"],
    [/\bnew Fuse\b/, "a fuzzy index built"],
    [/\bfireAndForget\b/, "a fire-and-forget call"],
    [/\btoPng\b/, "a picture capture"],
];

/** `source` with comments and `afterPaint( ... )` arguments replaced by spaces, line breaks kept. */
export function blankAllowed(source) {
    const out = source.split("");
    const blank = (from, to) => {
        for (let i = from; i < to; i++) if (out[i] !== "\n") out[i] = " ";
    };
    // Comments (the raw text is kept for the allow marker, read separately).
    const comment = /\/\*[\s\S]*?\*\/|\/\/[^\n]*/g;
    for (let m = comment.exec(source); m; m = comment.exec(source)) blank(m.index, m.index + m[0].length);
    // The argument of each afterPaint or afterControlPaint call, to its closing parenthesis.
    const call = /\b(?:afterPaint|afterControlPaint)\(/g;
    for (let m = call.exec(source); m; m = call.exec(source)) {
        let depth = 1;
        let i = m.index + m[0].length;
        for (; i < source.length && depth > 0; i++) {
            if (source[i] === "(") depth++;
            else if (source[i] === ")") depth--;
        }
        blank(m.index, i);
    }
    return out.join("");
}

/** The findings in one file's text: `{ line, what, text }`. */
export function scan(source) {
    const raw = source.split("\n");
    const lines = blankAllowed(source).split("\n");
    const found = [];
    lines.forEach((text, i) => {
        if (/instant-path: allow/.test(raw[i]) || (i > 0 && /instant-path: allow/.test(raw[i - 1]))) return;
        for (const [re, what] of FORBIDDEN) if (re.test(text)) found.push({ line: i + 1, what, text: raw[i].trim() });
    });
    return found;
}

function main() {
    const root = join(dirname(fileURLToPath(import.meta.url)), "..");
    let failed = 0;
    for (const file of FILES) {
        for (const f of scan(readFileSync(join(root, file), "utf8"))) {
            failed++;
            console.error(`${file}:${f.line}: ${f.what} before the paint: ${f.text}`);
        }
    }
    if (failed > 0) {
        console.error(`\n${failed} finding(s). Move it into an afterPaint(...) step, or mark the line "instant-path: allow <why>" if the key cannot do without it.`);
        process.exit(1);
    }
    console.log(`instant path: ${FILES.length} files clean`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) main();
