// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Settings view's type (settings-type.scss) is CSS, and jsdom runs none, so this compiles the real stylesheet and checks
// the rules that make a row easy to read: the name bold at the body size, the explanation a step smaller and muted, the group
// heading larger and bold, values italic, a caution in the warning colour, and theme tokens only (no colour of its own).

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const HERE = dirname(fileURLToPath(import.meta.url));
const css = sass.compile(join(HERE, "settings-type.scss"), { loadPaths: [HERE] }).css;

type Rule = { selectors: string[]; body: string };

function rules(source: string): Rule[] {
    const out: Rule[] = [];
    const re = /([^{}]+)\{([^{}]*)\}/g;
    for (let m = re.exec(source); m; m = re.exec(source)) out.push({ selectors: m[1].split(",").map((s) => s.trim()), body: m[2] });
    return out;
}

const all = rules(css);
const rule = (selector: string): Rule | undefined => all.find((r) => r.selectors.includes(selector));
const decl = (r: Rule | undefined, prop: string): string | undefined => new RegExp(`(?:^|;|\\s)${prop}:\\s*([^;]+)`).exec(r?.body ?? "")?.[1].trim();

describe("the Settings view's type", () => {
    it("sets a setting's name bold, at the body size, in the main colour", () => {
        const name = rule(".settings-view-container .ui-field-label");
        expect(decl(name, "font-weight")).toBe("var(--font-weight-bold)");
        expect(decl(name, "font-size")).toBe("var(--settings-name-size)");
        expect(decl(name, "color")).toBe("var(--main-text-color)");
    });

    it("sets the explanation a step smaller than the name, never bold, in the muted colour", () => {
        const explain = rule(".settings-view-container .ui-field-description");
        expect(explain?.selectors).toContain(".settings-view-container .ui-field-hint");
        expect(decl(explain, "font-size")).toBe("var(--settings-explain-size)");
        expect(decl(explain, "font-weight")).toBe("var(--font-weight-normal)");
        expect(decl(explain, "color")).toBe("var(--secondary-text-color)");
        const tokens = rule(".settings-view-container");
        expect(decl(tokens, "--settings-name-size")).toBe("var(--text-base)");
        expect(decl(tokens, "--settings-explain-size")).toBe("var(--text-sm)");
    });

    it("gives the sections' own notes the explanation's type, so none keeps its own size or colour", () => {
        const notes = rule(".settings-view-container .settings-note");
        for (const cls of [".settings-section-note", ".setting-devices-description", ".setting-presence-note", ".setting-fork-slugs-note", ".widget-row-description", ".kb-transfer-note"]) {
            expect(notes?.selectors, cls).toContain(`.settings-view-container ${cls}`);
        }
        expect(decl(notes, "font-size")).toBe("var(--settings-explain-size)");
        expect(decl(notes, "color")).toBe("var(--secondary-text-color)");
    });

    it("sets a group's heading larger than the name, bold, and no longer small upper-case", () => {
        const heading = rule(".settings-view-container .settings-subheader");
        expect(decl(heading, "font-size")).toBe("var(--settings-heading-size)");
        expect(decl(heading, "font-weight")).toBe("var(--font-weight-bold)");
        expect(decl(heading, "text-transform")).toBe("none");
        expect(decl(rule(".settings-view-container"), "--settings-heading-size")).toBe("var(--text-lg)");
    });

    it("draws values italic and cautions in the warning colour, outside the view too (a row's hover is drawn outside it)", () => {
        expect(decl(rule(".settings-value"), "font-style")).toBe("italic");
        expect(decl(rule(".settings-warning"), "color")).toBe("var(--warning-text-color)");
        expect(rule(".settings-view-container .settings-value")).toBeUndefined();
    });

    it("uses theme tokens only: no colour, size or weight of its own", () => {
        expect(css).not.toMatch(/#[0-9a-fA-F]{3,8}\b|rgba?\(|hsla?\(/);
        for (const r of all) {
            for (const prop of ["color", "font-size", "font-weight"]) {
                const v = decl(r, prop);
                if (v) expect(v, `${r.selectors[0]} ${prop}`).toMatch(/^var\(--[a-z0-9-]+\)$/);
            }
        }
    });
});
