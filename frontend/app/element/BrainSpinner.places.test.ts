// The four-block mark turns in two places only: the startup splash (index.html's #startup-loading) and the window-tab
// switch cover. Everywhere else, every cover of a single pane and the browser's load mark included, it is the fixed
// logo (#49953, after #49660): a turning mark costs a style recalculation per frame, which the operator saw as lag.
// This reads the sources, so a new place that turns it, or a stylesheet that animates the blocks on its own, fails here.

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const APP = join(dirname(fileURLToPath(import.meta.url)), "..");
const ROOT = join(APP, "..", "..");

function files(dir: string, pattern: RegExp): string[] {
    const out: string[] = [];
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const path = join(dir, entry.name);
        if (entry.isDirectory()) {
            if (entry.name !== "node_modules") out.push(...files(path, pattern));
        } else if (pattern.test(entry.name) && !/\.test\.(ts|tsx)$/.test(entry.name)) {
            out.push(path);
        }
    }
    return out;
}

const rel = (path: string): string => relative(APP, path).replace(/\\/g, "/");

describe("where the four-block mark turns", () => {
    it("is turned by the window-tab switch cover alone: it is the only <BrainSpinner flip />", () => {
        const flipping: string[] = [];
        let users = 0;
        for (const file of files(APP, /\.tsx$/)) {
            const tags = readFileSync(file, "utf8").match(/<BrainSpinner\b[^>]*>/g) ?? [];
            users += tags.length;
            if (tags.some((tag) => /\bflip\b/.test(tag))) flipping.push(rel(file));
        }
        expect(users, "the mark is drawn in several places").toBeGreaterThan(3);
        expect(flipping).toEqual(["workspace/tab-switch-cover.tsx"]);
    });

    it("has no stylesheet that animates the blocks but the spinner's own, behind .is-flipping", () => {
        const using = files(APP, /\.scss$/).filter((f) => /logo-flip/.test(readFileSync(f, "utf8"))).map(rel);
        // The generated mixin and keyframes, and the one stylesheet that includes the mixin.
        expect(using.sort()).toEqual(["_keyframes.scss", "element/BrainSpinner.scss", "element/_logo-flip.scss"]);
        const spinner = readFileSync(join(APP, "element/BrainSpinner.scss"), "utf8");
        expect(spinner).toMatch(/&\.is-flipping svg\s*\{[^}]*@include logo-flip\.logo-flip-rects/);
    });

    it("turns the splash's mark in index.html", () => {
        const html = readFileSync(join(ROOT, "index.html"), "utf8");
        expect(html).toMatch(/#startup-loading svg rect:nth-of-type\(1\)\s*\{\s*animation-name:\s*logo-flip-1/);
    });
});
