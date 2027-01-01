// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Unit tests for check-ui-primitives.mjs.
// Spec: docs/specs/SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md §7.

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
    badRadii,
    buttonViolations,
    HARD_ZERO,
    hardZeroViolations,
    MENUS_ALLOWLIST,
    zeroViolations,
    collect,
    colourLiterals,
    colourList,
    formatColourList,
    compare,
    followRenames,
    countButtons,
    countMenus,
    closeHoverOverrides,
    countCloseControls,
    countDiscardedClicks,
    CLOSE_CONTROLS_ALLOWLIST,
    deadFallbacks,
    declarations,
    handFocusRings,
    handRolledTags,
    controlTitleCount,
    nativeTitleAttributes,
    tipsOnDisabledElements,
    parseCatFileBatch,
    rawFieldProblems,
    rawTextFields,
    pickBase,
    rawDurations,
    rawFontSizes,
    rawZIndexes,
    resolveSelector,
    rootTokens,
    solidFills,
    stripComments,
    tsColourLiterals,
} from "./check-ui-primitives.mjs";

describe("SCSS walking", () => {
    it("resolves nesting with & and descendant selectors, across comma lists", () => {
        expect(resolveSelector("", ".a")).toBe(".a");
        expect(resolveSelector(".a", "&.is-active")).toBe(".a.is-active");
        expect(resolveSelector(".a", ".b")).toBe(".a .b");
        expect(resolveSelector(".a, .b", "&:hover")).toBe(".a:hover, .b:hover");
    });

    it("strips comments but keeps URLs and strings", () => {
        const out = stripComments('a { b: url(https://x/y); } // gone\n/* gone */ c { content: "//kept"; }');
        expect(out).toContain("https://x/y");
        expect(out).toContain('"//kept"');
        expect(out).not.toContain("gone");
    });

    it("attributes declarations to their resolved selector; at-rules add nothing, mixins are skipped", () => {
        const scss = `
            .btn {
                color: red;
                @container x (max-width: 10px) {
                    &.is-active { background: blue; }
                }
            }
            @mixin m { .inside { background: var(--accent-color); } }
            .w-#{$name} { width: 1px; }
        `;
        const decls = declarations(scss).map((d) => `${d.selector} | ${d.property}`);
        expect(decls).toEqual([".btn | color", ".btn.is-active | background", ".w-#{$name} | width"]);
    });
});

describe("rule 2: solid fills on controls", () => {
    it("flags a solid accent, error or success background on a control, with or without a fallback", () => {
        const scss = `
            .save-btn { background: var(--accent-color); }
            .rail-item.is-active { background-color: var(--error-color, #f00); }
            .toggle--on { background: var(--success-color) !important; }
        `;
        expect(solidFills(scss)).toEqual([".save-btn", ".rail-item.is-active", ".toggle--on"]);
    });

    it("ignores tints, non-controls and pseudo-element underlines", () => {
        const scss = `
            .save-btn { background: color-mix(in srgb, var(--accent-color) 12%, transparent); }
            .status-dot { background: var(--accent-color); }
            .tab.active .tab-inner::after { background: var(--accent-color); }
        `;
        expect(solidFills(scss)).toEqual([]);
    });
});

describe("rule 3: corner radii", () => {
    it("accepts 0, radius tokens, 50% and combinations of them", () => {
        const scss = `.a { border-radius: 0; } .b { border-radius: var(--radius-full); } .c { border-radius: 0 0 var(--radius-sm) 50%; }`;
        expect(badRadii(scss)).toEqual([]);
    });

    it("flags raw pixel radii", () => {
        const scss = `.a { border-radius: 4px; } .b { border-top-left-radius: 6px; }`;
        expect(badRadii(scss).map((d) => d.selector)).toEqual([".a", ".b"]);
    });

    it("flags raw pixel radii inside mixins", () => {
        const scss = `@mixin framed { border-radius: 4px; }`;
        expect(badRadii(scss, { includeMixins: true }).map((d) => d.value)).toEqual(["4px"]);
    });
});

describe("rules 5-9: the shared scales", () => {
    it("counts raw times in transition and animation declarations, not tokens or other properties", () => {
        const scss = `
            .a { transition: opacity 120ms ease, color var(--duration-fast) var(--ease-out); }
            .b { animation: spin 0.5s linear infinite; animation-delay: 1s; }
            .c { transition-duration: var(--duration-base); --x: 80ms; }
        `;
        expect(rawDurations(scss)).toBe(3);
    });

    it("counts raw durations, font sizes and z-indexes inside a mixin too", () => {
        const scss = `@mixin x { .item { transition: opacity 123ms; font-size: 11px; z-index: 3; } }`;
        expect(rawDurations(scss)).toBe(1);
        expect(rawFontSizes(scss)).toHaveLength(1);
        expect(rawZIndexes(scss)).toHaveLength(1);
    });

    it("counts a negative delay, but not a time inside a name", () => {
        const scss = `.a { animation-delay: -1s; transition-delay: -120ms; animation: tab-1s 2s; }`;
        expect(rawDurations(scss)).toBe(3);
    });

    it("counts font sizes given as raw px or rem only", () => {
        const scss = `.a { font-size: 12px; } .b { font-size: var(--text-sm); } .c { font-size: 0.9em; } .d { font-size: 9px !important; } .e { font-size: 0.75rem; }`;
        expect(rawFontSizes(scss).map((d) => d.selector)).toEqual([".a", ".d", ".e"]);
    });

    it("counts z-indexes given as raw numbers only", () => {
        const scss = `.a { z-index: 10; } .b { z-index: var(--z-modal); } .c { z-index: -1; } .d { z-index: auto; }`;
        expect(rawZIndexes(scss).map((d) => d.selector)).toEqual([".a", ".c"]);
    });

    it("counts :focus-visible rules that draw their own ring, not the mixin or a bare outline: none", () => {
        const scss = `
            .a:focus-visible { outline: 1px solid var(--accent-color); outline-offset: -1px; }
            .b { &:focus-visible { @include mixins.focus-ring; } }
            .c { &:hover, &:focus-visible { box-shadow: 0 0 0 1px red; } }
            .d:focus-visible { outline: none; }
            .e:focus { outline: 2px solid red; }
            .f:has(.g:focus-visible) { outline-color: red; }
        `;
        expect(handFocusRings(scss)).toEqual([".a:focus-visible", ".c:hover, .c:focus-visible", ".f:has(.g:focus-visible)"]);
    });

    it("counts colour literals, not black or white, tokens or colours built from a token", () => {
        const scss = `
            .a { color: #ef4444; background: rgba(245, 158, 11, 0.1); border-color: hsl(10 50% 50%); }
            .b { box-shadow: 0 2px 8px rgba(0, 0, 0, 0.3), 0 0 0 1px rgb(255 255 255 / 0.2); color: #fff; background: #000000; }
            .c { color: var(--error-color); background: rgba(var(--accent-color-rgb), 0.2); border-color: rgb(from var(--x) r g b); }
            .d { color: var(--color-error, #e5484d); background: color-mix(in srgb, #ef4444 12%, transparent); }
            .e { color: #fffa00; background: #00000040; --local: #123456; }
        `;
        expect(colourLiterals(scss).map((c) => c.literal)).toEqual([
            "#ef4444",
            "rgba(245, 158, 11, 0.1)",
            "hsl(10 50% 50%)",
            "#e5484d",
            "#ef4444",
            "#fffa00",
            "#123456",
        ]);
    });

    it("counts literals in SCSS variables, maps and @include arguments, not black, white or a token", () => {
        const scss = `
            $brand: #ef4444 !default;
            $neutral: #fff;
            $from-token: var(--accent-color);
            $map: (
                ok: rgb(1, 2, 3),
                shadow: rgba(0, 0, 0, 0.3),
            );
            @mixin glow($c) { box-shadow: 0 0 4px $c; }
            .a { $local: hsl(10 50% 50%); @include glow(#00ff88); color: $brand; }
            .b { @include glow(var(--accent-color)); @include panel(rgba(10, 20, 30, 0.5)) { color: red; } }
        `;
        expect(colourLiterals(scss).map((c) => [c.property, c.literal])).toEqual([
            ["$brand", "#ef4444"],
            ["$map", "rgb(1, 2, 3)"],
            ["$local", "hsl(10 50% 50%)"],
            ["@include", "#00ff88"],
            ["@include", "rgba(10, 20, 30, 0.5)"],
            ["color", "red"],
        ]);
    });

    it("leaves out lines marked fixed for stylelint, and palette tokens set on :root", () => {
        const scss = `
            :root { --palette: #e5484d; }
            .a { color: #ef4444; }
            /* stylelint-disable color-no-hex -- vendor colours */
            .b { color: #21262d; background: #161b22; }
            /* stylelint-enable color-no-hex */
            .c { color: #fff1a2; /* stylelint-disable-line color-no-hex */ background: #123456; }
            // stylelint-disable-next-line color-no-hex
            .d { color: #abcdef; }
            .e { color: #fedcba; }
        `;
        expect(colourLiterals(scss).map((c) => c.literal)).toEqual(["#ef4444", "#fedcba"]);
    });

    it("takes tokens set on :root, alone or in a list, and not inside an at-rule", () => {
        const scss = `
            :root { --text-2xs: 10px; --a: 1; }
            :root, .ui-density-comfortable { --b: 1; }
            @layer base { :root { --c: 1; } }
            @media (min-width: 1px) { :root { --in-media: 1; } }
            :root.am-uniform-fade { --scoped: 1; }
            [data-theme="x"] { --theme-only: 1; }
        `;
        expect(rootTokens(scss)).toEqual(["--text-2xs", "--a", "--b", "--c"]);
    });

    it("counts fallbacks on those tokens only, not in comments", () => {
        const tokens = new Set(["--radius-sm", "--error-color"]);
        const scss = `
            // var(--radius-sm, 4px) in a comment
            .a { border-radius: var(--radius-sm, 4px); color: var(--error-color, var(--x)); }
            .b { color: var(--pane-ring-color, #fff); background: var(--error-color); }
        `;
        expect(deadFallbacks(scss, tokens)).toBe(2);
    });
});

describe("collect", () => {
    const files = [
        { path: "frontend/app/view/x/x.tsx", source: '<button class="a" /><button class="b" />' },
        { path: "frontend/app/element/ui/Button.tsx", source: "<button />" },
        { path: "frontend/app/view/x/x.test.tsx", source: '<button />; el.style.setProperty("--set-in-test", "1")' },
        { path: "frontend/app/view/x/x.scss", source: ".x { color: var(--defined); background: var(--missing, red); }" },
        { path: "frontend/app/theme.scss", source: ":root { --defined: 1; }" },
        { path: "frontend/app/view/x/y.tsx", source: 'style={{ "--from-script": "1" }} class="z" />; css(`var(--from-script)`)' },
    ];

    it("counts buttons outside element/ui and outside tests", () => {
        expect(collect(files).buttons).toEqual({ "frontend/app/view/x/x.tsx": 2 });
    });

    it("finds variables defined nowhere, counting ones set from script as defined", () => {
        expect(collect(files).undefinedVars).toEqual(["--missing"]);
    });

    it("ignores variables mentioned only in script comments", () => {
        const commented = [
            ...files,
            { path: "frontend/app/view/x/c.ts", source: '/** falls back via `var(--doc, x)` */\n// var(--line)\nconst s = "var(--real)";' },
        ];
        expect(collect(commented).undefinedVars).toEqual(["--missing", "--real"]);
    });

    it("leaves Tailwind's, Font Awesome's and Shiki's own variables out", () => {
        const vendor = [
            ...files,
            { path: "frontend/app/v.scss", source: ".v { a: var(--tw-x); b: var(--fa-animation-duration, 1s); c: var(--shiki-dark-font-style); }" },
        ];
        expect(collect(vendor).undefinedVars).toEqual(["--missing"]);
    });

    it("doesn't take a name built in a template literal for a variable", () => {
        const built = [...files, { path: "frontend/app/view/x/t.ts", source: "const c = `var(--conn-icon-color-${n})`;" }];
        expect(collect(built).undefinedVars).toEqual(["--missing"]);
    });

    it("counts the scale rules per file, and fallbacks against every file's :root tokens", () => {
        const scaled = [
            ...files,
            {
                path: "frontend/app/view/x/s.scss",
                source: ".s { font-size: 11px; z-index: 3; transition: opacity 90ms; color: var(--defined, red); &:focus-visible { outline: 1px solid; } }",
            },
        ];
        const out = collect(scaled);
        expect(out.fontSizes).toEqual({ "frontend/app/view/x/s.scss": 1 });
        expect(out.zIndex).toEqual({ "frontend/app/view/x/s.scss": 1 });
        expect(out.durations).toEqual({ "frontend/app/view/x/s.scss": 1 });
        expect(out.fallbacks).toEqual({ "frontend/app/view/x/s.scss": 1 });
        expect(out.focusRings).toEqual({ "frontend/app/view/x/s.scss": 1 });
    });

    it("checks mixin radii in the shared color-section file", () => {
        const out = collect([
            {
                path: "frontend/app/element/ui/_color-section.scss",
                source: "@mixin framed { border-radius: 10px; }",
            },
        ]);
        expect(out.radius).toEqual({ "frontend/app/element/ui/_color-section.scss": 1 });
    });

    it("counts colour literals outside the theme files only", () => {
        const coloured = [
            { path: "frontend/app/view/x/c.scss", source: ".c { color: #ef4444; }" },
            { path: "frontend/app/theme.scss", source: ":root { --error-color: #ef4444; }" },
            { path: "frontend/app/themes/nord.scss", source: "[data-theme=nord] { --accent-color: #88c0d0; }" },
        ];
        expect(collect(coloured).colours).toEqual({ "frontend/app/view/x/c.scss": 1 });
    });

    it("lists each file's literals, most first, without the theme files, tests or black and white", () => {
        const files = [
            { path: "frontend/app/view/x/a.scss", source: ".a { color: #ef4444; }" },
            { path: "frontend/app/view/x/b.scss", source: "$c: #123456;\n.b { color: #abcdef; background: #000; }" },
            { path: "frontend/app/view/x/c.css", source: ".c { color: var(--x); }" },
            { path: "frontend/app/theme.scss", source: ":root { --e: #ef4444; }" },
            { path: "frontend/app/view/x/t.tsx", source: 'const s = { fill: "#EA4335" };' },
        ];
        const rows = colourList(files, "colours");
        expect(rows.map((r) => [r.path, r.literals.map((l) => `${l.line} ${l.literal}`)])).toEqual([
            ["frontend/app/view/x/b.scss", ["1 #123456", "2 #abcdef"]],
            ["frontend/app/view/x/a.scss", ["1 #ef4444"]],
        ]);
        expect(formatColourList(rows, "colours")).toBe(
            [
                "    2  frontend/app/view/x/b.scss",
                "         L1  #123456",
                "         L2  #abcdef",
                "    1  frontend/app/view/x/a.scss",
                "         L1  #ef4444",
                "3 colour literals in stylesheets, outside the theme files, in 2 files",
            ].join("\n")
        );
        expect(colourList(files, "tsColours").map((r) => r.path)).toEqual(["frontend/app/view/x/t.tsx"]);
    });

    it("doesn't count a variable set only by a test as defined", () => {
        const withUse = [...files, { path: "frontend/app/view/x/z.scss", source: ".z { color: var(--set-in-test); }" }];
        expect(collect(withUse).undefinedVars).toEqual(["--missing", "--set-in-test"]);
    });

    it("counts each <button", () => {
        expect(countButtons("<button>\n<button\n  type='x'>\n<buttons>")).toBe(2);
        // A comment that mentions the element isn't one.
        expect(countButtons("// not a native <button>\n/** nor a <button> here */\n<button>")).toBe(1);
    });
});

describe("rule 1: the hard zero", () => {
    const allow = { "frontend/app/a.tsx": { max: 1, reason: "r" } };

    it("passes with nothing, and refuses a button in the agent pane like anywhere else", () => {
        expect(buttonViolations({}, {})).toEqual([]);
        expect(buttonViolations({ "frontend/app/view/agent/x.tsx": 9 }, {})).toEqual(["buttons: frontend/app/view/agent/x.tsx has 9, allowed 0"]);
    });

    it("refuses a button anywhere else", () => {
        expect(buttonViolations({ "frontend/app/b.tsx": 1 }, {})).toEqual(["buttons: frontend/app/b.tsx has 1, allowed 0"]);
    });

    it("allows an allowlisted file up to its count only", () => {
        expect(buttonViolations({ "frontend/app/a.tsx": 1 }, allow)).toEqual([]);
        expect(buttonViolations({ "frontend/app/a.tsx": 2 }, allow)).toEqual(["buttons: frontend/app/a.tsx has 2, allowed 1"]);
    });

    it("asks for an allowlist entry to go once its file has no buttons", () => {
        expect(buttonViolations({}, allow)).toEqual(["buttons: frontend/app/a.tsx has none; remove it from the buttons allowlist"]);
    });
});

describe("hard zero for other rules", () => {
    it("works per rule, and covers the agent pane", () => {
        const counts = { "frontend/app/view/agent/a.scss": 3, "frontend/app/b.scss": 1 };
        expect(zeroViolations("zIndex", counts, {})).toEqual([
            "zIndex: frontend/app/b.scss has 1, allowed 0",
            "zIndex: frontend/app/view/agent/a.scss has 3, allowed 0",
        ]);
        expect(zeroViolations("buttons", counts, {})).toEqual([
            "buttons: frontend/app/b.scss has 1, allowed 0",
            "buttons: frontend/app/view/agent/a.scss has 3, allowed 0",
        ]);
    });

    it("checks every rule in the table against its own counts", () => {
        const hard = { zIndex: { "a.scss": { max: 1, reason: "r" } }, radius: {} };
        expect(hardZeroViolations({ zIndex: { "a.scss": 1 }, radius: { "r.scss": 1 } }, hard)).toEqual(["radius: r.scss has 1, allowed 0"]);
        expect(hardZeroViolations({ radius: {} }, hard)).toEqual(["zIndex: a.scss has none; remove it from the zIndex allowlist"]);
    });
});

describe("followRenames", () => {
    const baseline = { buttons: { "old.tsx": 2, "keep.tsx": 1 }, menus: { "old.tsx": 1 }, radius: {}, solidFills: [], undefinedVars: [] };

    it("moves a renamed file's counts to its new path, so the rename is not new hand-rolled UI", () => {
        const moved = followRenames(baseline, [["old.tsx", "new.tsx"]]);
        expect(moved.buttons).toEqual({ "new.tsx": 2, "keep.tsx": 1 });
        expect(moved.menus).toEqual({ "new.tsx": 1 });
        const current = { buttons: { "new.tsx": 2, "keep.tsx": 1 }, menus: { "new.tsx": 1 }, radius: {}, solidFills: [], undefinedVars: [] };
        expect(compare(current, moved)).toEqual({ grew: [], shrank: [] });
    });

    it("still catches a renamed file that gained a hand-rolled control, and leaves the original untouched", () => {
        const current = { buttons: { "new.tsx": 3, "keep.tsx": 1 }, menus: { "new.tsx": 1 }, radius: {}, solidFills: [], undefinedVars: [] };
        expect(compare(current, followRenames(baseline, [["old.tsx", "new.tsx"]])).grew).toEqual(["buttons: new.tsx has 3, base 2"]);
        expect(baseline.buttons["old.tsx"]).toBe(2);
    });
});

describe("compare", () => {
    const baseline = {
        buttons: { "a.tsx": 2 },
        radius: {},
        solidFills: ["x.scss :: .old-btn"],
        undefinedVars: ["--old"],
    };

    it("is clean at baseline", () => {
        expect(compare(structuredClone(baseline), baseline)).toEqual({ grew: [], shrank: [] });
    });

    it("reports growth, including in a file that was clean", () => {
        const current = { ...structuredClone(baseline), buttons: { "a.tsx": 3, "b.tsx": 1 } };
        expect(compare(current, baseline).grew).toEqual(["buttons: a.tsx has 3, base 2", "buttons: b.tsx has 1, base 0"]);
    });

    it("ratchets the scale counts per file too", () => {
        const current = { ...structuredClone(baseline), fontSizes: { "s.scss": 2 }, fallbacks: {} };
        const base = { ...baseline, fontSizes: { "s.scss": 1 }, fallbacks: { "s.scss": 3 } };
        expect(compare(current, base)).toEqual({
            grew: ["fontSizes: s.scss has 2, base 1"],
            shrank: ["fallbacks: s.scss has 0, base 3"],
        });
    });

    it("reports shrinkage separately from growth", () => {
        const current = { buttons: {}, radius: {}, solidFills: [], undefinedVars: [] };
        const { grew, shrank } = compare(current, baseline);
        expect(grew).toEqual([]);
        expect(shrank).toEqual(["buttons: a.tsx has 0, base 2", "solidFills: gone x.scss :: .old-btn", "undefinedVars: gone --old"]);
    });
});

describe("parseCatFileBatch", () => {
    it("splits blobs by their declared size, including newlines and multi-byte text", () => {
        const a = "line one\nline two\n";
        const b = "é ✓";
        const out = Buffer.concat([
            Buffer.from(`abc123 blob ${Buffer.byteLength(a)}\n${a}\n`),
            Buffer.from("frontend/missing.tsx missing\n"),
            Buffer.from(`def456 blob ${Buffer.byteLength(b)}\n${b}\n`),
        ]);
        expect(parseCatFileBatch(out)).toEqual([a, null, b]);
    });
});

describe("tsColourLiterals", () => {
    const literals = (source) => tsColourLiterals(source).map((c) => `${c.line} ${c.literal}`);

    it("finds hex and function colours in code, not pure black and white", () => {
        const source = 'const a = "#ef4444";\nconst b = `rgba(1, 2, 3, 0.5)`;\nconst c = ["#fff", "#000000", "rgb(255, 255, 255)"];';
        expect(literals(source)).toEqual(["1 #ef4444", "2 rgba(1, 2, 3, 0.5)"]);
    });

    it("skips comments, JSX comments and issue numbers", () => {
        const source = "// #123456\n/* #abcdef\n   #fedcba */\n{/* #334455 */}\nconst n = 'PR #1057 and #784';\nconst x = 1; // #aabbcc";
        expect(literals(source)).toEqual(["5 #784"]);
    });

    it("leaves out a line marked colour: fixed, on it or in the comment above", () => {
        const source = 'const a = "#EA4335"; // colour: fixed (brand)\n// colour: fixed (palette)\nconst b = "#4285F4";\nconst c = "#34A853";';
        expect(literals(source)).toEqual(["4 #34A853"]);
    });

    it("keeps line numbers when a comment follows a blank line", () => {
        const source = '\n// Introductory comment\nconst brand = "#EA4335"; // colour: fixed\nconst other = "#112233";';
        expect(literals(source)).toEqual(["4 #112233"]);
    });

    it("leaves channels built from variables alone", () => {
        expect(literals("const a = `rgba(${r}, ${g}, ${b}, ${alpha})`; const b = `rgba(${rgb[1]}, 0, 0, 1)`; const c = 'rgb(10, 20, 30)';")).toEqual(["1 rgb(10, 20, 30)"]);
    });

    it("leaves colours built from a token alone", () => {
        expect(literals('const a = "var(--x, red)"; const b = "rgb(from var(--y) r g b / 0.5)";')).toEqual([]);
    });

    it("is counted per file by collect, outside tests and type files", () => {
        const c = collect([
            { path: "frontend/app/a.tsx", source: 'const a = "#ef4444";' },
            { path: "frontend/app/a.test.tsx", source: 'const a = "#ef4444";' },
            { path: "frontend/types/x.d.ts", source: 'const a = "#ef4444";' },
        ]);
        expect(c.tsColours).toEqual({ "frontend/app/a.tsx": 1 });
    });
});

describe("pickBase", () => {
    it("uses the merge-base on a pull request", () => {
        expect(pickBase("mb", "head", "parent")).toBe("mb");
    });

    it("uses the previous commit on a push to the base branch, where the merge-base is HEAD", () => {
        // `previous` is the push's `before` commit when CI provides it, else HEAD^.
        expect(pickBase("head", "head", "before")).toBe("before");
    });

    it("has nothing to compare against for a root commit", () => {
        expect(pickBase("head", "head", null)).toBeNull();
    });
});

describe("rule 13: hand-drawn tags", () => {
    const box = "padding: 0 8px; font-size: var(--text-xs); border-radius: var(--radius-full);";
    const nl = "\n";

    it("counts a rule named like a tag that gives itself a box", () => {
        const scss = `.card-badge { ${box} } .row-chip { ${box} } .x-tag { ${box} } .a-pill { ${box} } .install-ribbon { ${box} }`;
        expect(handRolledTags(scss)).toEqual([".card-badge", ".row-chip", ".x-tag", ".a-pill", ".install-ribbon"]);
    });

    it("takes a background as the box, and padding-inline as padding", () => {
        expect(handRolledTags(".n-badge { padding-inline: 4px; font-size: 10px; background: var(--tint-2); }")).toEqual([".n-badge"]);
        expect(handRolledTags(".n-badge { padding: 4px; font-size: 10px; background-color: var(--tint-2); }")).toEqual([".n-badge"]);
    });

    it("adds up a rule written in two blocks, and resolves nesting", () => {
        const scss = ".list { .x-chip { padding: 0 4px; } .x-chip { font-size: 10px; border-radius: 0; } }";
        expect(handRolledTags(scss)).toEqual([".list .x-chip"]);
    });

    it("leaves out a rule that is only a colour or a position, a modifier, a state and a class not named like a tag", () => {
        expect(handRolledTags(".a-badge { color: red; position: absolute; }")).toEqual([]);
        expect(handRolledTags(`.a-badge--active { ${box} }`)).toEqual([]);
        expect(handRolledTags(`.a-badge:hover { ${box} }`)).toEqual([]);
        expect(handRolledTags(`.badges-row { ${box} }`)).toEqual([]);
        expect(handRolledTags(`.attachment { ${box} }`)).toEqual([]);
    });

    it("does not count a mixin's body, or a rule marked // tag: fixed (above it, on it or inside it)", () => {
        expect(handRolledTags(`@mixin m { .a-chip { ${box} } }`)).toEqual([]);
        expect(handRolledTags(`// tag: fixed - a toggle, not a tag${nl}.a-chip { ${box} }`)).toEqual([]);
        expect(handRolledTags(`.a-chip { // tag: fixed${nl}${box} }`)).toEqual([]);
        expect(handRolledTags(`.a-chip {${nl}padding: 0 4px;${nl}// tag: fixed${nl}font-size: 10px; border-radius: 0; }`)).toEqual([]);
        expect(handRolledTags(`// tag: fixed${nl}.a-chip { ${box} }${nl}${nl}${nl}${nl}.b-chip { ${box} }`)).toEqual([".b-chip"]);
    });

    it("collect counts them per file outside element/ui, and not in the kit itself", () => {
        const files = [
            { path: "frontend/app/view/x/x.scss", source: `.x-badge { ${box} } .y-tag { ${box} }` },
            { path: "frontend/app/element/ui/tag.scss", source: `.ui-tag { ${box} }` },
        ];
        expect(collect(files).tags).toEqual({ "frontend/app/view/x/x.scss": 2 });
    });

    it("compare fails a file whose count grows", () => {
        const { grew } = compare({ tags: { "a.scss": 3 } }, { tags: { "a.scss": 2 } });
        expect(grew).toEqual(["tags: a.scss has 3, base 2"]);
    });
});

describe("rule 14: titles on controls", () => {
    it("counts a title on a button, a link or an input, not one on text or a component", () => {
        const src = '<button title="a"/>;<a title="b"/>;<input title="c"/>;<span title="d"/>;<td title="e"/>;<Button title="f"/>';
        expect(controlTitleCount(src)).toBe(3);
    });
});

describe("rule 14: native title= labels", () => {
    const lines = (src) => nativeTitleAttributes(src);

    it("counts a title on a lowercase element, with its line", () => {
        const src = 'const a = <button title="Close" onClick={f}>x</button>;\nconst b = (\n    <span\n        class="k"\n        title={label()}\n    />\n);';
        expect(lines(src)).toEqual([1, 5]);
    });

    it("does not count a title prop on a component, or the word title elsewhere", () => {
        const src = '<Modal title="Settings" /><Pill title="x" /><div class="title" data-title="x">{props.title}</div>';
        expect(lines(src)).toEqual([]);
    });

    it("skips option, optgroup, iframe and an element marked data-native-title", () => {
        const src = '<option title="a"/><optgroup title="b"/><iframe title="c"/><span data-native-title title="d"/>';
        expect(lines(src)).toEqual([]);
    });

    it("is not thrown off by braces, arrows and strings inside other attributes", () => {
        const src =
            '<button onClick={() => { if (a > b) go({ x: "}" }); }} class={`a ${b ? "c" : "d"}`} title="Go">x</button>' +
            "<div title='single' />";
        expect(lines(src)).toEqual([1, 1]);
    });

    it("does not take a generic or a comparison for a tag", () => {
        const src = 'const m = new Map<string, number>(); const [a] = createSignal<string>("x"); const t = a<b ? 1 : 2; foo(title="x")';
        expect(lines(src)).toEqual([]);
    });

    it("ignores titles in comments", () => {
        expect(lines('// <span title="x" />\n/* <div title="y"/> */')).toEqual([]);
    });

    it("is counted per file outside element/ui and tests, and compared like the others", () => {
        const files = [
            { path: "frontend/app/view/x/x.tsx", source: '<button title="a"/><span title="b"/>' },
            { path: "frontend/app/element/ui/IconButton.tsx", source: '<button title="kit"/>' },
            { path: "frontend/app/view/x/x.test.tsx", source: '<button title="test"/>' },
        ];
        const now = collect(files);
        expect(now.nativeTitles).toEqual({ "frontend/app/view/x/x.tsx": 2 });
        const before = collect([{ path: "frontend/app/view/x/x.tsx", source: '<button title="a"/>' }]);
        expect(compare(now, before).grew).toEqual(["nativeTitles: frontend/app/view/x/x.tsx has 2, base 1"]);
        expect(compare(before, now).shrank).toEqual(["nativeTitles: frontend/app/view/x/x.tsx has 1, base 2"]);
    });
});

describe("rule 14: native titles are a hard zero", () => {
    it("refuses a title on text, and allows only what CONTROL_TITLES_ALLOWLIST lists for a control", () => {
        const files = [
            { path: "frontend/app/view/x/x.tsx", source: '<span title="a"/>' },
            { path: "frontend/app/window/logo-menu.tsx", source: '<button title="menu"/>' },
        ];
        expect(hardZeroViolations(collect(files))).toContain("nativeTitles: frontend/app/view/x/x.tsx has 1, allowed 0");
        expect(hardZeroViolations(collect(files)).filter((v) => v.startsWith("nativeTitles") && v.includes("logo-menu"))).toEqual([]);
    });
});

describe("rule 14: a hover label on a disabled element", () => {
    const hits = (src) => tipsOnDisabledElements(src).map((t) => `${t.line}:${t.name}`);

    it("flags {...tip()} and data-hover-tip on an element that is itself disabled", () => {
        const src =
            '<button disabled {...tip("a")}>x</button>\n<input {...tip("b")} disabled={busy()} />\n' +
            '<span data-hover-tip="c" disabled>y</span>';
        expect(hits(src)).toEqual(["1:button", "2:input", "3:span"]);
    });

    it("lets a tip sit on a wrapper around a disabled control, or on an element that is not disabled", () => {
        const src =
            '<span class="ui-tooltip-anchor" {...tip("a")}><button disabled>x</button></span>\n' +
            '<button {...tip("b")}>y</button><td {...tip("c")}>z</td>';
        expect(hits(src)).toEqual([]);
    });

    it("is a hard zero everywhere, counted per file outside element/ui and tests", () => {
        const files = [
            { path: "frontend/app/view/x/x.tsx", source: '<button disabled {...tip("a")}/>' },
            { path: "frontend/app/element/ui/Button.tsx", source: '<button disabled {...tip("a")}/>' },
            { path: "frontend/app/view/x/x.test.tsx", source: '<button disabled {...tip("a")}/>' },
        ];
        const now = collect(files);
        expect(now.disabledTips).toEqual({ "frontend/app/view/x/x.tsx": 1 });
        expect(hardZeroViolations(now)).toContain("disabledTips: frontend/app/view/x/x.tsx has 1, allowed 0");
    });
});

describe("rule 15: hand-written text fields", () => {
    it("does not count an input whose type is a choice between a checkbox and a radio, but does count a type it cannot read", () => {
        expect(rawTextFields('<input type={q.multi ? "checkbox" : "radio"} />')).toEqual([]);
        expect(rawTextFields('<input type={q?.multi ? "checkbox" : "radio"} />')).toEqual([]);
        expect(rawTextFields('<input type={multi ? "checkbox" : kind()} />')).toEqual([1]);
        expect(rawTextFields('<input type={multi ? kind() : "radio"} />')).toEqual([1]);
        expect(rawTextFields('<input type={kind === "x" ? "checkbox" : "radio"} />')).toEqual([]);
        expect(rawTextFields('<input type={kind()} />')).toHaveLength(1);
        expect(rawTextFields('<input type={wide() ? "text" : "radio"} />')).toHaveLength(1);
    });

    const lines = (src) => rawTextFields(src);

    it("counts a textarea and a text input, with the line", () => {
        const src = '<textarea class="a" />\n<input type="text" value={v()} />\n<input value="x" />\n<input type={kind()} />';
        expect(lines(src)).toEqual([1, 2, 3, 4]);
    });

    it("counts every type that holds text", () => {
        const src = ["text", "search", "email", "url", "tel", "password", "number"].map((t) => `<input type="${t}"/>`).join("");
        expect(lines(src)).toHaveLength(7);
        expect(lines("<input type={'search'} /><input type='url' />")).toHaveLength(2);
    });

    it("does not count an input that isn't a text field", () => {
        const src = ["checkbox", "radio", "range", "file", "color", "date", "button", "hidden"].map((t) => `<input type="${t}"/>`).join("");
        expect(lines(src)).toEqual([]);
    });

    it("skips an element marked data-raw-text-field, and a kit component or a generic", () => {
        const src = '<input data-raw-text-field /><TextInput value="a" /><TextArea /><Show when={a<b}>x</Show>';
        expect(lines(src)).toEqual([]);
    });

    it("is not thrown off by braces and strings in other attributes", () => {
        const src = '<input onInput={(e) => { if (a > b) go({ x: "}" }); }} class={`a ${b ? "c" : "d"}`} />';
        expect(lines(src)).toEqual([1]);
    });

    it("ignores comments", () => {
        expect(lines('// <input />\n/* <textarea /> */')).toEqual([]);
    });

    it("is counted per file outside element/ui and tests, and compared like the others", () => {
        const files = [
            { path: "frontend/app/view/x/x.tsx", source: "<input /><textarea />" },
            { path: "frontend/app/element/ui/inputs.tsx", source: "<input /><textarea />" },
            { path: "frontend/app/view/x/x.test.tsx", source: "<input />" },
        ];
        const now = collect(files);
        expect(now.textFields).toEqual({ "frontend/app/view/x/x.tsx": 2 });
        const before = collect([{ path: "frontend/app/view/x/x.tsx", source: "<input />" }]);
        expect(compare(now, before).grew).toEqual(["textFields: frontend/app/view/x/x.tsx has 2, base 1"]);
        expect(compare(before, now).shrank).toEqual(["textFields: frontend/app/view/x/x.tsx has 1, base 2"]);
    });

    it("wants a reason and an accessible name on a field marked raw", () => {
        const ok = '<input data-raw-text-field="an inline editor, not a form field" aria-label="Name" />';
        expect(rawTextFields(ok)).toEqual([]);
        expect(rawFieldProblems(ok)).toEqual([]);
        expect(rawFieldProblems('<input aria-label="Name" />')).toEqual([]);
        expect(rawFieldProblems('<input data-raw-text-field aria-label="Name" />')).toEqual([1]);
        expect(rawFieldProblems('<input data-raw-text-field="" aria-label="Name" />')).toEqual([1]);
        expect(rawFieldProblems('<input data-raw-text-field="  " aria-label="Name" />')).toEqual([1]);
        expect(rawFieldProblems('<input data-raw-text-field="why" />')).toEqual([1]);
        expect(rawFieldProblems('<input data-raw-text-field="why" aria-label="" />')).toEqual([1]);
        expect(rawFieldProblems('<input data-raw-text-field="why" placeholder="Name" title="Name" />')).toEqual([1]);
    });

    it("takes a name given by an expression or by aria-labelledby, and a reason in braces", () => {
        expect(rawFieldProblems('<textarea data-raw-text-field={"why"} aria-label={label()} />')).toEqual([]);
        expect(rawFieldProblems('<input data-raw-text-field="why" aria-labelledby="x" />')).toEqual([]);
        expect(rawFieldProblems('<input data-raw-text-field={why()} aria-label="Name" />')).toEqual([1]);
    });

    it("is a hard zero everywhere, counted per file outside element/ui and tests", () => {
        const bad = '<input data-raw-text-field="why" />';
        const files = [
            { path: "frontend/app/view/x/x.tsx", source: bad },
            { path: "frontend/app/element/ui/TextInput.tsx", source: bad },
            { path: "frontend/app/view/x/x.test.tsx", source: bad },
        ];
        const now = collect(files);
        expect(now.rawFieldProblems).toEqual({ "frontend/app/view/x/x.tsx": 1 });
        expect(hardZeroViolations(now)).toContain("rawFieldProblems: frontend/app/view/x/x.tsx has 1, allowed 0");
    });
});

describe("closeControls (rule 17)", () => {
    it("counts a ✕ drawn by hand: an xmark icon, a Font Awesome class, a glyph; not the kit control, a comment or a ×", () => {
        const source = [
            '<IconButton icon="xmark" label="Dismiss" />',
            '<i class="fa-solid fa-xmark" />',
            '<button>✕</button>',
            '<CloseButton label="Dismiss" onClick={x} />',
            '// icon="xmark" in a comment',
            '/* fa-xmark too */',
            '<span>{w}×{h}</span>',
        ].join("\n");
        // The IconButton counts for its icon and for its Dismiss label; both say it is a hand-built close.
        expect(countCloseControls(source)).toBe(4);
    });

    it("counts a plain Button that only says Close or Dismiss, not a CloseButton with text or other words", () => {
        expect(countCloseControls("<Button onClick={() => close()()}>Close</Button>")).toBe(1);
        expect(countCloseControls('<Button tone="quiet">\n  Dismiss\n</Button>')).toBe(1);
        expect(countCloseControls('<CloseButton text="Close" onClick={() => close()()} />')).toBe(0);
        expect(countCloseControls("<Button onClick={save}>Close and save</Button>")).toBe(0);
        expect(countCloseControls("<Button>Cancel</Button>")).toBe(0);
    });
    it("counts the other names of a ✕ (icon props, data rows, Font Awesome classes), a stand-alone × or ⨯, and an entity", () => {
        expect(countCloseControls('<IconButton icon="times" />')).toBe(1);
        expect(countCloseControls('{ icon: "circle-xmark", label: "x" }')).toBe(1);
        expect(countCloseControls("const row = { icon: 'xmark' };")).toBe(1);
        expect(countCloseControls('<i class="fa-solid fa-square-xmark" />')).toBe(1);
        expect(countCloseControls('<i class="fa-solid fa-x" />')).toBe(1);
        expect(countCloseControls('makeIconClass("times")')).toBe(1);
        expect(countCloseControls("<button>×</button>")).toBe(1);
        expect(countCloseControls('const mark = "⨯";')).toBe(1);
        expect(countCloseControls("<button>&#215;</button>")).toBe(1);
        expect(countCloseControls("<button>&#10005;</button>")).toBe(1);
    });

    it("leaves what only looks like one: a size, a count, a failed-state ✗, an icon that merely starts with x", () => {
        expect(countCloseControls("<span>{w}×{h}</span>")).toBe(0);
        expect(countCloseControls("<span>1.5×</span>")).toBe(0);
        expect(countCloseControls('const c = "rustc.exe ×3";')).toBe(0);
        expect(countCloseControls('const failed = "✗";')).toBe(0);
        expect(countCloseControls('<i class="fa-solid fa-x-ray" />')).toBe(0);
        expect(countCloseControls('<IconButton icon="xray" />')).toBe(0);
    });

    it("counts a control that only says Close or Dismiss in its label, but not the kit's CloseButton", () => {
        expect(countCloseControls('<IconButton icon="angles-left" label="Close panel" />')).toBe(1);
        expect(countCloseControls('<button aria-label="Dismiss notice" />')).toBe(1);
        expect(countCloseControls('<CloseButton label="Dismiss" onClick={() => go()} />')).toBe(0);
        expect(countCloseControls('<IconButton label="Open" />')).toBe(0);
    });

    it("is a hard zero except for the status ✕s and the rows' pictures named, each with a reason", () => {
        expect(Object.keys(CLOSE_CONTROLS_ALLOWLIST).sort()).toEqual([
            "frontend/app/element/quicktips-state.ts",
            "frontend/app/modals/conntypeahead-items.ts",
            "frontend/app/statusbar/UpdateStatus.tsx",
            "frontend/app/store/command-registry.ts",
            "frontend/app/view/agent/defaults/cli-catalog.ts",
            "frontend/app/view/browser/browser-reload-button.ts",
            "frontend/app/view/settings/sections/recording-section.tsx",
            "frontend/app/view/term/termViewModel.ts",
        ]);
        for (const entry of Object.values(CLOSE_CONTROLS_ALLOWLIST)) expect(entry.reason.length).toBeGreaterThan(30);
        expect(hardZeroViolations({ closeControls: { "frontend/app/view/x/x.tsx": 1 } }, { closeControls: {} })).toEqual([
            "closeControls: frontend/app/view/x/x.tsx has 1, allowed 0",
        ]);
    });
});

describe("closeControls (rule 17): the kit's red hover stays the kit's", () => {
    it("counts a host stylesheet that sets the hover or press of .ui-close, not one that places it or reveals it from a parent", () => {
        expect(closeHoverOverrides(".panel .ui-close:hover { background: blue; }")).toBe(1);
        expect(closeHoverOverrides(".ui-close:active:not(:disabled) { color: blue; }")).toBe(1);
        expect(closeHoverOverrides(".tab:hover .ui-close { opacity: 1; }")).toBe(0);
        expect(closeHoverOverrides(".panel .ui-close { margin-left: auto; }")).toBe(0);
        expect(closeHoverOverrides("/* .ui-close:hover { x } */ .a { b: c; }")).toBe(0);
    });

    it("gives a widget the same control: am-widget.css has a close class that goes red on hover and press", () => {
        const css = readFileSync(new URL("../sdk/widget-sdk/am-widget.css", import.meta.url), "utf8");
        expect(css).toMatch(/button\.am-close:hover\s*\{[^}]*background:\s*var\(--am-error\)/);
        expect(css).toMatch(/button\.am-close:active\s*\{[^}]*background:/);
        expect(css).toMatch(/button\.am-close:focus-visible/);
    });
});

describe("menus (rule 16)", () => {
    it("is a hard zero except for the window-chrome menus named, each with a reason", () => {
        expect(Object.keys(MENUS_ALLOWLIST).sort()).toEqual([
            "frontend/app/window/action-widgets.tsx",
            "frontend/app/window/logo-menu.tsx",
            "frontend/app/window/titlebar-context-menu.tsx",
        ]);
        for (const entry of Object.values(MENUS_ALLOWLIST)) expect(entry.reason.length).toBeGreaterThan(40);
        expect(hardZeroViolations({ menus: { "frontend/app/window/logo-menu.tsx": 1 } }, { menus: MENUS_ALLOWLIST })).toEqual([
            "menus: frontend/app/window/action-widgets.tsx has none; remove it from the menus allowlist",
            "menus: frontend/app/window/titlebar-context-menu.tsx has none; remove it from the menus allowlist",
        ]);
        expect(hardZeroViolations({ menus: { "frontend/app/view/x/x.tsx": 1 } }, { menus: {} })).toEqual(["menus: frontend/app/view/x/x.tsx has 1, allowed 0"]);
    });

    it("holds the tags rule at a hard zero, with no allowlist", () => {
        expect(HARD_ZERO.tags).toEqual({});
        expect(hardZeroViolations({ tags: { "a.scss": 1 } }, { tags: {} })).toEqual(["tags: a.scss has 1, allowed 0"]);
        expect(hardZeroViolations({ tags: {} }, { tags: {} })).toEqual([]);
    });


    it("counts the older menu systems and a hand-made role=menu, not the kit Menu or a comment", () => {
        const source = [
            "<FlyoutMenu items={a}><i/></FlyoutMenu>",
            "<PopoverMenu items={b} />",
            "<MenuButton text=\"x\" />",
            "<div role=\"menu\" />",
            "ContextMenuModel.showContextMenu(items, e);",
            "<Menu anchor={a} items={c} onClose={d} />",
            "// <FlyoutMenu />",
        ].join("\n");
        expect(countMenus(source)).toBe(5);
    });

    it("is counted per file outside element/ui and tests, and a new one fails the compare", () => {
        const files = [
            { path: "frontend/app/view/x/x.tsx", source: "<FlyoutMenu/><div role=\"menu\"/>" },
            { path: "frontend/app/element/ui/Menu.tsx", source: "<div role=\"menu\"/>" },
            { path: "frontend/app/view/x/x.test.tsx", source: "<FlyoutMenu/>" },
        ];
        const now = collect(files);
        expect(now.menus).toEqual({ "frontend/app/view/x/x.tsx": 2 });
        const before = collect([{ path: "frontend/app/view/x/x.tsx", source: "<FlyoutMenu/>" }]);
        expect(compare(now, before).grew).toEqual(["menus: frontend/app/view/x/x.tsx has 2, base 1"]);
        expect(compare(before, now).shrank).toEqual(["menus: frontend/app/view/x/x.tsx has 1, base 2"]);
    });
});

describe("discardedClicks (rule 18)", () => {
    it("counts a kit button whose onClick starts with void, in one line, over several lines and in a block", () => {
        const source = [
            '<Button onClick={() => void save()}>Save</Button>',
            '<IconButton icon="copy" label="Copy" onClick={(e) => void copy(e)} />',
            '<CloseButton',
            '    label="Dismiss"',
            '    onClick={() =>',
            '        void dismiss(id)',
            '    }',
            '/>',
            '<Button onClick={() => { void install(); }}>Install</Button>',
        ].join("\n");
        expect(countDiscardedClicks(source)).toBe(4);
    });

    it("does not count a handler that returns its promise, a plain element, a comment, or a line marked quick action", () => {
        const source = [
            '<Button onClick={() => save()}>Save</Button>',
            '<Button onClick={save}>Save</Button>',
            '<div onClick={() => void save()}>x</div>',
            '// <Button onClick={() => void save()}>',
            '<Button onClick={() => void openLink(url)}>Open</Button> // quick action: opens a link',
            '{/* quick action: reveals the file */}',
            '<IconButton icon="folder" label="Reveal" onClick={() => void reveal(path)} />',
        ].join("\n");
        expect(countDiscardedClicks(source)).toBe(0);
    });

    it("counts a handler with typed parameters like an untyped one", () => {
        const source = [
            '<Button onClick={(e: MouseEvent) => void save(e)}>Save</Button>',
            '<IconButton icon="x" label="X" onClick={(e: React.MouseEvent<HTMLButtonElement>) => void drop(e)} />',
            '<Button onClick={async (e: MouseEvent): Promise<void> => void save(e)}>Save</Button>',
            '<Button onClick={(e: MouseEvent) => save(e)}>Save</Button>',
        ].join("\n");
        expect(countDiscardedClicks(source)).toBe(3);
    });

    it("does not count a handler inside a JSX comment or a multiline block comment", () => {
        const source = [
            '{/* <Button onClick={() => void save()} /> */}',
            '/*',
            ' <Button onClick={() => void save()}>Save</Button>',
            ' */',
            '<Button onClick={() => void real()}>Real</Button>',
        ].join("\n");
        expect(countDiscardedClicks(source)).toBe(1);
    });

    it("does not take a slash-star inside a string for the start of a comment", () => {
        const source = [
            '<input type="file" accept="image/*" />',
            '<Button onClick={() => void save()}>Save</Button>',
            '<input accept="*/*" />',
            '<Button onClick={() => void other()}>Other</Button>',
            '{/* upload controls */}',
        ].join("\n");
        expect(countDiscardedClicks(source)).toBe(2);
    });

    it("still reads a quick action marker written as a comment on the line above", () => {
        const source = ["{/* quick action: opens a link */}", '<Button onClick={() => void open(url)}>Open</Button>'].join("\n");
        expect(countDiscardedClicks(source)).toBe(0);
    });

    it("takes a button from the tag it is on, not from one before it", () => {
        const source = [
            '<div onClick={() => void a()}>',
            '    <Button onClick={() => b()}>B</Button>',
            '</div>',
            '<Button density="compact" disabled={busy()} onClick={() => void c()}>C</Button>',
        ].join("\n");
        expect(countDiscardedClicks(source)).toBe(1);
    });

    it("is counted per file by collect, outside the kit", () => {
        const source = '<Button onClick={() => void save()}>Save</Button>';
        const counts = collect([
            { path: "frontend/app/view/a/a.tsx", source },
            { path: "frontend/app/element/ui/Button.tsx", source },
        ]);
        expect(counts.discardedClicks).toEqual({ "frontend/app/view/a/a.tsx": 1 });
    });

    it("fails a file that gains one against its base, and passes one that loses one", () => {
        const base = { discardedClicks: { "frontend/app/view/a/a.tsx": 2 } };
        expect(compare({ discardedClicks: { "frontend/app/view/a/a.tsx": 3 } }, base).grew).toEqual([
            "discardedClicks: frontend/app/view/a/a.tsx has 3, base 2",
        ]);
        expect(compare({ discardedClicks: { "frontend/app/view/a/a.tsx": 1 } }, base).grew).toEqual([]);
    });
});
