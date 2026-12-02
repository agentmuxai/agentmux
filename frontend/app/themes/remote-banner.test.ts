// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Remote banner (view/agent/RemotePaneBanner.tsx) sits on a red of its own, so a pane that shows another
 * computer's agent is never taken for a local one. Its words read at 4.5:1 or better on that red, and the red
 * stands off the pane's own background by 3:1 or better, in every theme (the remote panes spec, section 6). A theme
 * with no pair of its own takes the base pair from theme.scss. Read from the theme files, so a later tweak can't
 * drop one below the bar.
 */

import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

type Rgb = [number, number, number];

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** `rgb(…)`/`rgba(…)` or `#rrggbb`, ignoring alpha; null for anything else. */
function parse(value: string | undefined): Rgb | null {
    if (!value) return null;
    const m = value.match(/rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/);
    if (m) return [Number(m[1]), Number(m[2]), Number(m[3])];
    const h = value.match(/#([0-9a-f]{3}|[0-9a-f]{6})\b/i);
    if (!h) return null;
    const hex = h[1].length === 3 ? [...h[1]].map((c) => c + c).join("") : h[1];
    return [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16)) as Rgb;
}

function luminance([r, g, b]: Rgb): number {
    const ch = (c: number) => {
        const s = c / 255;
        return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b);
}

function contrast(a: Rgb, b: Rgb): number {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
}

/** A token's value in a block of SCSS (the first match). */
const token = (scss: string, name: string) => scss.match(new RegExp(`--${name}:\\s*([^;]+);`))?.[1];

const base = read("../theme.scss");

const themes = readdirSync(new URL("./", import.meta.url))
    .filter((f) => f.endsWith(".scss") && f !== "index.scss")
    .map((f) => f.replace(/\.scss$/, ""));

describe("the Remote banner's colours", () => {
    for (const id of ["default", ...themes]) {
        const own = id === "default" ? "" : read(`./${id}.scss`);
        const pick = (name: string) => parse(token(own, name)) ?? parse(token(base, name));

        it(`has words at 4.5:1 on its red, and a red 3:1 off the pane, on ${id}`, () => {
            const [words, red, pane] = [pick("remote-banner-fg"), pick("remote-banner-bg"), pick("main-bg-color")];
            expect(words && red && pane, "the words, the red and the pane resolve").toBeTruthy();
            expect(contrast(words!, red!), "words on the red").toBeGreaterThanOrEqual(4.5);
            expect(contrast(red!, pane!), "the red against the pane").toBeGreaterThanOrEqual(3);
        });
    }

    it("is still red: the red channel leads in every theme", () => {
        for (const id of ["default", ...themes]) {
            const own = id === "default" ? "" : read(`./${id}.scss`);
            const red = parse(token(own, "remote-banner-bg")) ?? parse(token(base, "remote-banner-bg"));
            expect(red, id).toBeTruthy();
            const [r, g, b] = red!;
            expect(r > g + 40 && r > b + 40, id).toBe(true);
        }
    });
});
