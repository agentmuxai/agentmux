// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The New task form's placeholder, the agent composer's hint and the factory offer's "What's a factory?" link must
 * read at 4.5:1 on the theme's own surface and on white, light grey and dark pane backdrops, in a dark and a light app
 * theme. Compiles the real placeholder, input, Kanban, factory-offer and agent-composer styles, plus the real Tailwind
 * stylesheet the app loads after app.scss, and measures them in Chrome; prints each hint and typed-text contrast so
 * the gap is visible. Skips, rather than fails, on a machine with no usable browser (layout-browser.ts findBrowser).
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { compile as compileTailwind } from "@tailwindcss/node";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";

import { deriveInk } from "@/app/backdrop/ink";
import { overlayScopeVars, scopeVars } from "@/app/backdrop/scope";
import { parseColor, contrast, resolveTheme } from "@/app/element/ui/theme-test-utils";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const FRONTEND = join(__dirname, "../../..");
const css = [
    sass.compile(join(__dirname, "../../reset.scss")).css,
    sass.compile(join(__dirname, "../../element/ui/ui.scss")).css,
    sass.compile(join(__dirname, "kanban.scss")).css,
    sass.compile(join(__dirname, "../factory/factory-offer.scss")).css,
    sass.compile(join(__dirname, "../factory/factory-template-options.scss")).css,
    sass.compile(join(__dirname, "../../element/anchored-popover.scss")).css,
    sass.compile(join(__dirname, "../people/share/share.scss")).css,
    sass.compile(join(__dirname, "../agent/styles/_pending-footer.scss")).css,
].join("\n");

// The real Tailwind stylesheet the app imports after app.scss, compiled the way the Vite plugin builds it. Its
// base-layer placeholder rule is what a base-layer rule in reset.scss would lose to.
let tailwindCss = "";
beforeAll(async () => {
    const tailwind = await compileTailwind(readFileSync(join(FRONTEND, "tailwindsetup.css"), "utf8"), {
        base: FRONTEND,
        onDependency: () => {},
    });
    tailwindCss = tailwind.build([]);
});

const THEMES = ["omarchy-anduril-bluechip", "omarchy-catppuccin-latte"] as const;
const BACKDROPS: Record<string, string | null> = {
    none: null,
    white: "#ffffff",
    "light-grey": "#d4d4d4",
    dark: "#1c1c1c",
};

const APP_TOKENS = [
    "--main-bg-color",
    "--main-text-color",
    "--secondary-text-color",
    "--placeholder-text-color",
    "--accent-color",
    "--accent-fg-color",
    "--link-color",
    "--border-color",
];

function themeStyle(themeId: string): { style: string; surface: string } {
    const theme = resolveTheme(themeId);
    const vars: string[] = ["--window-opacity:1"];
    for (const name of APP_TOKENS) {
        const rgb = theme.pick(name.slice(2));
        if (!rgb) throw new Error(`${themeId}: cannot resolve ${name}`);
        vars.push(`${name}:rgb(${rgb.join(",")})`);
    }
    return { style: vars.join(";"), surface: `rgb(${theme.pick("main-bg-color")!.join(",")})` };
}

function varsStyle(vars: Record<string, string>): string {
    return ["--window-opacity:1", ...Object.entries(vars).map(([name, value]) => `${name}:${value}`)].join(";");
}

function backdropStyle(hex: string | null): { scope?: string; overlay?: string } {
    if (!hex) return {};
    const vars = scopeVars(deriveInk(hex));
    return { scope: varsStyle(vars), overlay: varsStyle(overlayScopeVars(vars)) };
}

const CASES = THEMES.flatMap((theme) =>
    Object.entries(BACKDROPS).map(([backdrop, hex]) => {
        const { scope, overlay } = backdropStyle(hex);
        return { id: `${theme}--${backdrop}`, theme, hex, ...themeStyle(theme), scope, overlay };
    })
);

const BASE_TOKENS = `body{margin:0;font:13px Arial,sans-serif}
:root{--space-1:4px;--space-2:8px;--space-3:12px;--radius-sm:3px;--text-sm:12px;--text-base:13px;--text-xs:11px;
--font-sans:Arial,sans-serif;--duration-fast:0s;--leading-tight:1.2}`;

const MEASURE = `
const flat = (fg, bg, opacity = 1) => {
  const canvas = document.createElement("canvas");
  canvas.width = 1;
  canvas.height = 1;
  const ctx = canvas.getContext("2d");
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, 1, 1);
  ctx.globalAlpha = opacity;
  ctx.fillStyle = fg;
  ctx.fillRect(0, 0, 1, 1);
  return Array.from(ctx.getImageData(0, 0, 1, 1).data.slice(0, 3));
};
const placeholder = (el, bg) => {
  const s = getComputedStyle(el, "::placeholder");
  const opacity = Number.parseFloat(s.opacity);
  return flat(s.color, bg, Number.isFinite(opacity) ? opacity : 1);
};
const results = {};
for (const id of ${JSON.stringify(CASES.map((c) => c.id))}) {
  const pane = document.getElementById(id);
  const offer = pane.querySelector(".factory-offer");
  const bg = getComputedStyle(offer).backgroundColor;
  const bgRgb = flat(bg, "rgb(255,255,255)");
  const bgCss = "rgb(" + bgRgb.join(",") + ")";
  const share = pane.querySelector(".share-popover");
  const shareBg = flat(getComputedStyle(share).backgroundColor, "rgb(255,255,255)");
  results[id] = {
    bg: bgRgb,
    typed: flat(getComputedStyle(pane.querySelector(".kanban-drawer__text")).color, bgCss),
    typedInput: flat(getComputedStyle(pane.querySelector(".ui-input")).color, bgCss),
    typedAgent: flat(getComputedStyle(pane.querySelector(".agent-input")).color, bgCss),
    docs: flat(getComputedStyle(pane.querySelector(".factory-offer__docs")).color, bgCss),
    prompt: placeholder(pane.querySelector(".kanban-drawer__text"), bgCss),
    answer: placeholder(pane.querySelector(".drawer-answer"), bgCss),
    input: placeholder(pane.querySelector(".ui-input"), bgCss),
    agent: placeholder(pane.querySelector(".agent-input"), bgCss),
    shareBg,
    share: flat(getComputedStyle(pane.querySelector(".share-panel__title")).color, "rgb(" + shareBg.join(",") + ")"),
  };
}
const out = document.createElement("pre");
out.id = "result";
out.textContent = JSON.stringify(results);
document.body.appendChild(out);
`;

const MARKUP = (c: (typeof CASES)[number]) => `<div id="${c.id}" class="app" style="background:${c.surface};color:var(--main-text-color);padding:8px;${c.style}">
  <div class="kanban-pane"${c.scope ? ` style="${c.scope}"` : ""}>
    <section class="factory-offer" aria-label="Set up a factory">
      <div class="factory-offer__links"><a class="factory-offer__docs" href="#docs">What's a factory?</a></div>
    </section>
    <form class="kanban-new">
      <input class="ui-input" placeholder="Task title">
      <textarea class="kanban-drawer__text" rows="4" placeholder="The full instruction, as a prompt the agent can act on alone"></textarea>
      <div class="kanban-drawer"><textarea class="kanban-drawer__text drawer-answer" rows="3" placeholder="Your answer to the agent"></textarea></div>
    </form>
    <div class="agent-view"><div class="agent-footer"><div class="agent-input-container">
      <textarea class="agent-input" rows="2" placeholder="Send message to Claude"></textarea>
    </div></div></div>
  </div>
  <div class="anchored-popover"${c.overlay ? ` style="${c.overlay}"` : ""}>
    <div class="anchored-popover-body share-popover">
      <div class="share-panel"><div class="share-panel__title">Share Main</div></div>
    </div>
  </div>
</div>`;

describe.skipIf(!BROWSER)("Kanban text on a pane backdrop", () => {
    it("keeps the New task placeholder and the What's a factory? link at 4.5:1", async () => {
        const html = `<!doctype html><meta charset="utf-8"><style>${BASE_TOKENS}\n${css}\n${tailwindCss}</style>${CASES.map(MARKUP).join("")}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const measured = await measureInBrowser<
            Record<
                string,
                {
                    bg: number[];
                    typed: number[];
                    typedInput: number[];
                    typedAgent: number[];
                    docs: number[];
                    prompt: number[];
                    answer: number[];
                    input: number[];
                    agent: number[];
                    shareBg: number[];
                    share: number[];
                }
            >
        >(BROWSER!, html, { width: 900, height: 3000 });
        const failures: string[] = [];
        for (const c of CASES) {
            const m = measured[c.id];
            const bg = parseColor(`rgb(${m.bg.join(",")})`)!;
            for (const [name, rgb, bgRgb] of [
                ["What's a factory?", m.docs, m.bg],
                ["Share panel title", m.share, m.shareBg],
            ] as const) {
                const ratio = contrast(parseColor(`rgb(${rgb.join(",")})`)!, parseColor(`rgb(${bgRgb.join(",")})`)!);
                if (ratio < 4.5) failures.push(`${c.id} ${name}: ${ratio.toFixed(2)}:1`);
            }
            for (const [name, hintRgb, typedRgb] of [
                ["New task prompt", m.prompt, m.typed],
                ["Drawer answer", m.answer, m.typed],
                ["New task title", m.input, m.typedInput],
                ["Agent composer", m.agent, m.typedAgent],
            ] as const) {
                const hint = parseColor(`rgb(${hintRgb.join(",")})`)!;
                const typed = parseColor(`rgb(${typedRgb.join(",")})`)!;
                const hintRatio = contrast(hint, bg);
                if (hintRatio < 4.5) {
                    const gap = contrast(hint, typed);
                    failures.push(
                        `${c.id} ${name} hint: ${hintRatio.toFixed(2)}:1 vs typed ${contrast(typed, bg).toFixed(2)}:1, gap ${gap.toFixed(2)}:1`
                    );
                }
            }
        }
        expect(failures).toEqual([]);
    }, 90_000);
});
