// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The scoped theme token stylesheet gives the same computed colours as the inherited tokens it replaces
 * (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.8, §10): compiled theme/backdrop/notification/app CSS plus a few probe
 * rules, measured in a real browser with the tokens registered non-inherited and the generated sheet prepended,
 * against the inherited baseline, across a dark theme, a light theme and a backdrop pane (including an inverse toast
 * inside it, an inline var() style, an SVG presentation attribute, a pseudo-element, a local token and keyframes).
 */

import { join } from "node:path";
import * as sass from "sass";
import { beforeAll, describe, expect, it } from "vitest";
import { isLightTheme } from "@/app/menu/base-menus";
import { resolveTheme } from "@/app/element/ui/theme-test-utils";
import { BUILTINS, deriveBuiltin } from "@/app/backdrop/builtins";
import { mirrorScopeVars, scopeVars } from "@/app/backdrop/scope";
import { buildThemeScopeCss } from "./theme-scope-model";
import { planThemeRules, scanStyleRules } from "./theme-token-scope";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT } from "../view/agent/components/layout-browser";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const APP = join(__dirname, "..");
const PROBES = `/* probe */
.probe-color { color: var(--main-text-color); background-color: var(--main-bg-color); border: 1px solid var(--border-color); }
.probe-error { color: var(--error-text-color); background: var(--error-bg); }
.probe-mixed { color: color-mix(in srgb, var(--accent-color) 50%, var(--main-text-color)); }
.probe-tw { background-color: var(--color-hoverbg); color: var(--color-foreground); }
.probe-rgb { box-shadow: 0 0 0 2px rgba(var(--accent-color-rgb), 0.25); color: var(--menu-danger-text-color); }
.probe-menu-shadow { box-shadow: var(--menu-shadow); }
.probe-num { opacity: var(--search-dim-opacity); color: var(--error-text-color); }
.probe-local { --local-tone: color-mix(in srgb, var(--accent-color) 40%, transparent); color: var(--local-tone); }
.probe-local .probe-local-child { color: var(--local-tone); }
.probe-pseudo::before { content: "x"; color: var(--secondary-text-color); }
.probe-anim { animation: probe-accent 1s paused; color: #010203; }
@keyframes probe-accent { 0% { color: var(--accent-color); } 100% { color: #040506; } }`;

function compiledCss(): string {
    const files = ["theme.scss", "themes/index.scss", "backdrop/backdrop.scss", "notification/notificationbubbles.scss", "notification/notificationitem.scss", "app.scss"];
    return (
        files.map((f) => sass.compile(join(APP, f), { loadPaths: [APP], quietDeps: true, logger: sass.Logger.silent }).css).join("\n") +
        "\n" +
        PROBES
    );
}

const inlineStyle = (vars: Record<string, string>) =>
    Object.entries(vars)
        .map(([k, v]) => `${k}:${v}`)
        .join(";");

function scopeAttrs(theme: string): string {
    const light = isLightTheme(theme);
    return `data-theme="${theme}" data-skin="omarchy"${light ? ' data-theme-polarity="light"' : ""}`;
}

function bodyOverride(scoped: boolean): string {
    return scoped ? "--main-bg-color:#123456;--lx-main-bg-color:#123456" : "--main-bg-color:#123456";
}

function dom(vars: Record<string, string>, scoped: boolean): string {
    const scope = inlineStyle({ "color-scheme": "dark", ...vars });
    return `
<div id="page">
  <div class="probe-color" id="color">color</div>
  <div class="probe-error" id="error">error</div>
  <div class="probe-mixed" id="mixed">mixed</div>
  <div class="probe-tw" id="tw">tailwind</div>
  <div class="probe-rgb" id="rgb">rgb</div>
  <div class="probe-menu-shadow" id="menu-shadow">shadow</div>
  <div class="probe-num" id="num">num</div>
  <div class="probe-local" id="local"><span class="probe-local-child" id="local-child">child</span></div>
  <div class="probe-pseudo" id="pseudo">pseudo</div>
  <div class="probe-anim" id="anim">anim</div>
  <div id="inline" style="color: var(--warning-color); background-color: var(--main-bg-color)">inline</div>
  <svg width="10" height="10"><rect id="svgrect" width="10" height="10" fill="var(--process-kind-shells)" /></svg>
  <div class="notification-stack-bar" id="stack">stack</div>
  <div class="notification-bubble"><div class="notification-inner"><div class="notification-message" id="message">message</div></div></div>
  <div id="override-wrap" style="${bodyOverride(scoped)}"><div class="probe-color" id="override-color">override</div></div>
  <div class="pane-scope" data-backdrop="" style="${scope}">
    <div class="probe-color" id="b-color">backdrop color</div>
    <div class="probe-error" id="b-error">backdrop error</div>
    <div class="notification-bubble"><div class="notification-inner"><div class="notification-message" id="b-message">backdrop message</div></div></div>
    <div id="b-inline" style="color: var(--warning-color)">backdrop inline</div>
  </div>
  <div class="pane-stack" data-backdrop="" style="${scope}">
    <div class="probe-color" id="stack-color">stack color</div>
  </div>
  <div class="block-frame-default" data-backdrop="" style="${scope}">
    <div class="probe-color" id="frame-color">frame color</div>
  </div>
</div>`;
}

function measureScript(): string {
    const ids = ["color", "error", "mixed", "tw", "rgb", "menu-shadow", "num", "local", "local-child", "anim", "inline", "stack", "message", "override-color", "b-color", "b-error", "b-message", "b-inline", "stack-color", "frame-color"];
    return `<script>
window.addEventListener("load", () => {
  const ids = ${JSON.stringify(ids)};
  const el = (id) => document.getElementById(id);
  const px = (id) => { const s = getComputedStyle(el(id)); return { color: s.color, bg: s.backgroundColor, border: s.borderTopColor, fill: s.fill, shadow: s.boxShadow, opacity: s.opacity }; };
  const out = {};
  for (const id of ids) out[id] = px(id);
  out.pseudo = getComputedStyle(el("pseudo"), "::before").color;
  out.svg = getComputedStyle(el("svgrect")).fill;
  out.rootBg = getComputedStyle(el("color")).backgroundColor;
  out.animToken = getComputedStyle(el("anim")).getPropertyValue("--accent-color").trim();
  document.getElementById("result").textContent = JSON.stringify({ out });
});
</script>`;
}

function page(theme: string, css: string, scoped: boolean, plan?: ReturnType<typeof planThemeRules>): string {
    const vars = scoped ? mirrorScopeVars(scopeVars(deriveBuiltin("teal", "dark")!)) : scopeVars(deriveBuiltin("teal", "dark")!);
    const register = scoped && plan ? plan.changing.map((name) => `CSS.registerProperty({name:${JSON.stringify(name)},syntax:"*",inherits:false});`).join("") : "";
    const sheet = scoped && plan ? buildThemeScopeCss(plan, theme) : "";
    return `<!doctype html><html ${scopeAttrs(theme)} style="--window-opacity:0.8"><head><meta charset="utf-8">
<style id="am-theme-token-scope">${sheet}</style>
<style>${css}</style>
<script>${register}</script>
</head><body><div id="result-host"></div>${dom(vars, scoped)}<pre id="result"></pre>${measureScript()}</body></html>`;
}

describe("the scoped stylesheet matches the inherited token cascade", () => {
    const css = compiledCss();
    let plan: ReturnType<typeof planThemeRules>;

    beforeAll(() => {
        const st = document.createElement("style");
        st.textContent = css;
        document.head.appendChild(st);
        plan = planThemeRules(scanStyleRules(document.styleSheets));
        st.remove();
    });

    it.each(["omarchy-anduril-bluechip", "omarchy-white", "omarchy-nord"])("matches for %s", async (theme) => {
        if (!BROWSER) return;
        expect(plan.changing).toContain("--main-text-color");
        const baseline = await measureInBrowser<{ out: Record<string, unknown> }>(BROWSER, page(theme, css, false), { width: 900, height: 700 });
        const scoped = await measureInBrowser<{ out: Record<string, unknown> }>(BROWSER, page(theme, css, true, plan), { width: 900, height: 700 });
        expect(scoped.out).toEqual(baseline.out);
        // The resolved theme values the generated sheet carries match the theme table the JS reads.
        const accent = resolveTheme(theme).raw("accent-color")!;
        expect(scoped.out.animToken).toBe(accent);
    });
});
