// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's summary items and version chip show the bar's inset accent ring when the keyboard reaches them
 * (Tab), at 100% and 200% chrome zoom in a dark and a light theme; a mouse click leaves no ring. The compiled
 * StatusBar and UI stylesheets are loaded in a real browser; skips with no usable browser.
 */
import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { resolveTheme } from "@/app/element/ui/theme-test-utils";
import { findBrowser, NO_BROWSER_HINT } from "@/app/view/agent/components/layout-browser";
import { driveInBrowser, type DrivenPage } from "@/app/view/agent/components/layout-drive";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);
const CSS = [
    sass.compile(join(__dirname, "StatusBar.scss"), { loadPaths: [join(__dirname, "..")] }).css,
    sass.compile(join(__dirname, "../element/ui/ui.scss"), { loadPaths: [join(__dirname, "..")] }).css,
].join("\n");

const THEMES = { dark: "omarchy-anduril-bluechip", light: "omarchy-catppuccin-latte" } as const;
const BASE_TOKENS =
    "--space-0-5:2px;--space-1:4px;--space-1-5:6px;--space-2:8px;--space-3:12px;--text-2xs:10px;--text-3xs:9px;--text-xs:11px;" +
    "--radius-sm:3px;--font-sans:Arial,sans-serif;--font-mono:monospace;--z-status-bar:10;--duration-spin:1s;--ease-standard:ease;" +
    "--ui-height:24px;--ui-font-size:12px;--ui-icon-size:12px;--ui-pad-y:4px;--ui-pad-x:8px";

function themeTokens(id: string): string {
    const theme = resolveTheme(id);
    return ["accent-color", "main-bg-color", "main-text-color", "secondary-text-color", "border-color", "status-bar-bg", "hover-bg-color", "warning-text-color"]
        .map((name) => {
            const rgb = theme.pick(name);
            return rgb ? `--${name}:rgb(${rgb.join(",")})` : "";
        })
        .filter(Boolean)
        .join(";");
}

interface Case {
    id: string;
    theme: keyof typeof THEMES;
    zoom: 1 | 2;
    accent: string;
}

const CASES: Case[] = (Object.keys(THEMES) as Array<keyof typeof THEMES>).flatMap((themeName) =>
    ([1, 2] as const).map((zoom) => {
        const rgb = resolveTheme(THEMES[themeName]).pick("accent-color")!;
        return { id: `${themeName}-${zoom}`, theme: themeName, zoom, accent: `rgb(${rgb.join(", ")})` };
    })
);

const BUTTONS = ["agents", "asks", "version"] as const;

function fixture(): string {
    const bars = CASES.map(
        (c) => `<div class="status-bar" data-case="${c.id}" style="${BASE_TOKENS};${themeTokens(THEMES[c.theme])};--zoomfactor:${c.zoom}">
  <div class="status-bar-left">
    <div class="status-bar-item status-summary">
      <button type="button" class="ui-button ui-button--chrome status-summary__part" data-button="agents" aria-label="Agents">1</button>
    </div>
    <div class="status-bar-item status-summary">
      <button type="button" class="ui-button ui-button--chrome status-summary__part status-summary__part--waits" data-button="asks" aria-label="Asks">1</button>
    </div>
  </div>
  <div class="status-bar-right">
    <button type="button" class="status-version clickable" data-button="version" aria-label="Version">v0.60.97</button>
  </div>
</div>`
    ).join("\n");
    return `<!doctype html><meta charset="utf-8"><style>${CSS}html,body{margin:0;background:#777}.case{margin:8px}</style>
<div class="case">${bars}</div>`;
}

interface Focus {
    caseId: string | null;
    button: string | null;
    focusVisible: boolean;
    opacity: string;
    outlineStyle: string;
    outlineWidth: string;
    outlineOffset: string;
    outlineColor: string;
}

const READ_FOCUS = `(() => {
    const el = document.activeElement;
    if (!(el instanceof HTMLElement) || !el.matches("[data-button]")) return { caseId: null, button: null, focusVisible: false, opacity: "0", outlineStyle: "none", outlineWidth: "0px", outlineOffset: "0px", outlineColor: "" };
    const s = getComputedStyle(el);
    return {
        caseId: el.closest("[data-case]")?.getAttribute("data-case") ?? null,
        button: el.getAttribute("data-button"),
        focusVisible: el.matches(":focus-visible"),
        opacity: s.opacity,
        outlineStyle: s.outlineStyle,
        outlineWidth: s.outlineWidth,
        outlineOffset: s.outlineOffset,
        outlineColor: s.outlineColor,
    };
})()`;

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

const SIZE = { width: 1000, height: 560 };

describe.skipIf(!BROWSER)("status bar keyboard focus ring", () => {
    it("shows the bar's inset accent ring on every summary item and the version chip by keyboard, at 100% and 200% zoom in dark and light, and none on mouse click", async () => {
        const result = await driveInBrowser(BROWSER!, fixture(), SIZE, async (p: DrivenPage) => {
            const byKeyboard: Focus[] = [];
            for (const c of CASES) {
                for (const button of BUTTONS) {
                    await p.key("Tab", "Tab", 9);
                    await pause(15);
                    const focus = await p.eval<Focus>(READ_FOCUS);
                    byKeyboard.push(focus);
                    if (focus.caseId !== c.id || focus.button !== button) {
                        throw new Error(`Tab reached ${focus.caseId}/${focus.button}, expected ${c.id}/${button}`);
                    }
                }
            }
            const byMouse: Focus[] = [];
            for (const c of CASES) {
                for (const button of ["agents", "version"] as const) {
                    const rect = await p.eval<{ x: number; y: number }>(
                        `(() => { const b = document.querySelector('[data-case="${c.id}"] [data-button="${button}"]').getBoundingClientRect(); return { x: b.left + b.width / 2, y: b.top + b.height / 2 }; })()`
                    );
                    await p.mouse("mouseMoved", rect.x, rect.y);
                    await p.mouse("mousePressed", rect.x, rect.y);
                    await p.mouse("mouseReleased", rect.x, rect.y);
                    await pause(15);
                    byMouse.push(await p.eval<Focus>(READ_FOCUS));
                }
            }
            return { byKeyboard, byMouse };
        });
        expect(result.byKeyboard).toHaveLength(CASES.length * BUTTONS.length);
        for (let i = 0; i < result.byKeyboard.length; i++) {
            const c = CASES[Math.floor(i / BUTTONS.length)];
            const f = result.byKeyboard[i];
            expect(f, `${c.id} ${f.button}`).toMatchObject({
                caseId: c.id,
                button: BUTTONS[i % BUTTONS.length],
                focusVisible: true,
                outlineStyle: "solid",
                outlineWidth: "2px",
                outlineOffset: "-2px",
                outlineColor: c.accent,
            });
            if (f.button === "version") expect(f.opacity, `${c.id} version is not dimmed when focused`).toBe("1");
        }
        expect(result.byMouse).toHaveLength(CASES.length * 2);
        for (const f of result.byMouse) {
            expect(f.focusVisible, `${f.caseId} ${f.button}`).toBe(false);
            expect(f.outlineStyle, `${f.caseId} ${f.button}`).toBe("none");
        }
    });
});
