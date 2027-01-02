// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The panes that follow a backdrop (the agent pane, files, editor, Kanban and Swarm; docs/specs/SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md §7.6, check 3, the part that
// needs no browser). A pane's scope re-points a list of tokens (frontend/app/backdrop/mapped-tokens.json) and the
// generated `_aliases.scss` re-resolves what reads them. A token that theme.scss sets to a FIXED colour on `:root` and
// is in neither group stays window-themed inside a pane, so the agent pane must not read one unless it is named here,
// with why. A new fixed-colour token, or a new use of one, fails this until it is mapped or listed.
//
// What this cannot see (the look check does): a computed colour in a running window, a colour set from script, and a
// token set per theme in themes/*.scss rather than on theme.scss's `:root`.

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { dependentAliases, mappedNames, rootDefaults, varsIn } from "./gen-backdrop-aliases.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const PANE_DIRS = ["agent", "files", "editor", "kanban", "swarm"].map((view) => join(ROOT, "frontend/app/view", view));
const COLOUR = /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|oklch|oklab)\(|\bcolor-mix\(/i;

/** Tokens these panes read that stay a fixed colour inside a backdrop, and why that is right. */
const KEEPS = {
    "--shadow-lg": "a black drop shadow reads the same on any surface",
    "--jump-mark-color": "the yellow of the mark a jump leaves, one colour in every backdrop; scope.ts gives a pale pane its dark line (view/agent/styles/jump-mark.styles.test.ts)",
    "--remote-banner-bg": "the Remote band is one red in every backdrop, so a remote pane is never taken for a local one (themes/remote-banner.test.ts holds its contrast)",
    "--remote-banner-fg": "the words on the Remote band's red, paired with it in every theme",
    "--window-close-hover-bg": "the Windows close-button red, fixed by the platform",
    "--window-close-press-bg": "the Windows close-button red, fixed by the platform",
    "--conn-icon-color-1": "a workflow step's colour in the task timeline: it says which step, against a legend, so it is one colour in every backdrop",
    "--conn-icon-color-4": "a workflow step's colour in the task timeline: it says which step, against a legend, so it is one colour in every backdrop",
    "--conn-icon-color-6": "a workflow step's colour in the task timeline: it says which step, against a legend, so it is one colour in every backdrop",
    "--conn-icon-color-7": "a workflow step's colour in the task timeline: it says which step, against a legend, so it is one colour in every backdrop",
    "--find-current-bg": "the amber of the find's current match, one colour in every backdrop so it is never taken for the accent (view/agent/search/search-dim-contrast.test.ts holds its contrast)",
    "--find-current-text": "the dark words on the find's current match, paired with its amber in every theme",
};

const stripComments = (text) => text.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^[ \t]*\/\/.*$/gm, "");

function agentSources(dirs = PANE_DIRS, out = []) {
    for (const dir of dirs) for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const full = join(dir, entry.name);
        if (entry.isDirectory()) agentSources([full], out);
        else if (/\.(s?css|tsx?)$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name) && !entry.name.endsWith(".d.ts")) out.push(full);
    }
    return out;
}

const defaults = rootDefaults(readFileSync(join(ROOT, "frontend/app/theme.scss"), "utf8"));
const mapped = JSON.parse(readFileSync(join(ROOT, "frontend/app/backdrop/mapped-tokens.json"), "utf8"));
const mappedSet = new Set(mappedNames(mapped));
const derived = new Set(dependentAliases(defaults, mapped));

/** `:root` tokens set to a colour that no pane scope reaches: not mapped, not an alias of a mapped token. */
const fixedColour = new Set(
    [...defaults]
        .filter(([name, value]) => COLOUR.test(value) && !mappedSet.has(name) && !derived.has(name) && !varsIn(value).some((v) => mappedSet.has(v) || derived.has(v)))
        .map(([name]) => name)
);

/** Each fixed-colour token these panes read, with the files that read it. */
function fixedColourUses() {
    const uses = new Map();
    for (const file of agentSources()) {
        const text = stripComments(readFileSync(file, "utf8"));
        for (const m of text.matchAll(/var\(\s*(--[\w-]+)/g)) {
            if (!fixedColour.has(m[1])) continue;
            uses.set(m[1], (uses.get(m[1]) ?? new Set()).add(file.slice(ROOT.length + 1)));
        }
    }
    return uses;
}

describe("a pane that follows a backdrop", () => {
    const uses = fixedColourUses();
    const named = new Set(Object.keys(KEEPS));

    it("reads no fixed-colour token that a pane scope does not reach, other than those named above", () => {
        const stray = [...uses].filter(([token]) => !named.has(token)).map(([token, files]) => `${token} (${[...files].join(", ")})`);
        expect(stray, "map the token in frontend/app/backdrop/mapped-tokens.json (and run node scripts/gen-backdrop-aliases.mjs), or list it in KEEPS with why").toEqual([]);
    });

    it("has no rgba() literal in the files, editor, Kanban and Swarm stylesheets: a white or black tint is a colour no backdrop reaches", () => {
        // The agent pane keeps a few (shadows, a scrim) that its own look checks cover; these four have none to keep.
        const found = agentSources(PANE_DIRS.slice(1))
            .filter((file) => file.endsWith(".scss"))
            .filter((file) => /\brgba?\(\s*\d/.test(stripComments(readFileSync(file, "utf8"))))
            .map((file) => file.slice(ROOT.length + 1));
        expect(found, "use a token (--tertiary-text-color, --hover-bg-color) or a color-mix of the pane's ink").toEqual([]);
    });

    it("lists only tokens it still reads, so the list can't go stale", () => {
        const unused = [...named].filter((token) => !uses.has(token));
        expect(unused, "remove them from KEEPS").toEqual([]);
    });

    it("keeps a reason for every token it keeps", () => {
        for (const [token, why] of Object.entries(KEEPS)) expect(why.length, token).toBeGreaterThan(10);
    });

    it("reaches the tokens the agent pane paints with most: the panel, modal, hover, strip and grey colours, and the terminal palette its transcript reads", () => {
        for (const token of ["--panel-bg-color", "--modal-bg-color", "--hover-bg-color", "--tab-strip-bg", "--block-bg-solid-color", "--grey-text-color", ...mapped.ansi]) {
            expect(mappedSet.has(token), token).toBe(true);
        }
    });

    it("keeps the window's own warning colour as it is inside a pane: defined on :root, listed window-level, and not re-resolved", () => {
        expect(defaults.has("--app-warning-color")).toBe(true);
        expect(mapped.windowLevel).toContain("--app-warning-color");
        const aliases = readFileSync(join(ROOT, "frontend/app/backdrop/_aliases.scss"), "utf8");
        expect(aliases).not.toContain("--app-warning-color");
    });

    it("sees what it should: the scan finds the agent pane's files and a known fixed colour", () => {
        expect(agentSources().length).toBeGreaterThan(100);
        expect(fixedColour.has("--shadow-lg")).toBe(true);
        // The attention magenta keeps its hue in a pane but is no longer a fixed colour: the scope gives it the ink that reads there.
        expect(fixedColour.has("--attention-color")).toBe(false);
        expect(fixedColour.has("--main-text-color")).toBe(false);
    });
});
