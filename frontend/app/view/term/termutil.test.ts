// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { clearTerminalBackground, computeTheme, termViewName, tryDeriveTermThemeFromCss } from "./termutil";

const TERM_TOKENS: Record<string, string> = {
    "--term-black": "#000000",
    "--term-red": "#cc0000",
    "--term-green": "#4e9a06",
    "--term-yellow": "#c4a000",
    "--term-blue": "#3465a4",
    "--term-magenta": "#bc3fbc",
    "--term-cyan": "#06989a",
    "--term-white": "#d0d0d0",
    "--term-bright-black": "#555753",
    "--term-bright-red": "#ef2929",
    "--term-bright-green": "#58c142",
    "--term-bright-yellow": "#fce94f",
    "--term-bright-blue": "#32afff",
    "--term-bright-magenta": "#ad7fa8",
    "--term-bright-cyan": "#34e2e2",
    "--term-bright-white": "#e7e7e7",
    "--term-gray": "#8b918a",
    "--term-cmdtext": "#ffffff",
    "--term-foreground": "#d3d7cf",
    "--term-background": "#000000",
    "--term-selection-background": "#ffffff60",
    "--term-cursor-accent": "#000000",
};

function setTermTokens(tokens: Record<string, string>, dataTheme?: string) {
    const cssText = Object.entries(tokens)
        .map(([k, v]) => `${k}: ${v};`)
        .join(" ");
    let styleEl = document.getElementById("test-term-tokens") as HTMLStyleElement | null;
    if (!styleEl) {
        styleEl = document.createElement("style");
        styleEl.id = "test-term-tokens";
        document.head.appendChild(styleEl);
    }
    styleEl.textContent = `:root { ${cssText} }`;
    if (dataTheme) {
        document.documentElement.setAttribute("data-theme", dataTheme);
    } else {
        document.documentElement.removeAttribute("data-theme");
    }
}

afterEach(() => {
    document.getElementById("test-term-tokens")?.remove();
    document.documentElement.removeAttribute("data-theme");
});

describe("tryDeriveTermThemeFromCss", () => {
    it("maps every --term-* custom property to the matching TermThemeType field", () => {
        setTermTokens(TERM_TOKENS, "dracula");
        const theme = tryDeriveTermThemeFromCss();
        expect(theme).not.toBeNull();
        expect(theme!.black).toBe("#000000");
        expect(theme!.brightWhite).toBe("#e7e7e7");
        expect(theme!.gray).toBe("#8b918a");
        expect((theme as any).cmdtext).toBe("#ffffff");
        expect(theme!.foreground).toBe("#d3d7cf");
        expect(theme!.background).toBe("#000000");
        expect(theme!.selectionBackground).toBe("#ffffff60");
        expect((theme as any).cursorAccent).toBe("#000000");
        expect(theme!["display:name"]).toBe("App theme (dracula)");
    });

    it("falls back to the foreground color for cursor (no dedicated --term-cursor token)", () => {
        setTermTokens(TERM_TOKENS);
        const theme = tryDeriveTermThemeFromCss();
        expect(theme!.cursor).toBe(theme!.foreground);
    });

    it("labels the default (no data-theme attribute) case as 'default'", () => {
        setTermTokens(TERM_TOKENS);
        const theme = tryDeriveTermThemeFromCss();
        expect(theme!["display:name"]).toBe("App theme (default)");
    });

    it("returns null when --term-background/--term-foreground aren't defined", () => {
        setTermTokens({});
        const theme = tryDeriveTermThemeFromCss();
        expect(theme).toBeNull();
    });
});

// Moved from BlockFrame's `view === "term"` special case (Pane Tab contract
// Phase 5): the terminal names itself after the agent CLI it runs.
describe("termViewName", () => {
    it("is the agent a terminal runs, from AGENTMUX_AGENT_ID in cmd:env", () => {
        expect(termViewName({ "cmd:env": { AGENTMUX_AGENT_ID: "claude" } } as any)).toBe("claude");
        expect(termViewName({ controller: "cmd", "cmd:env": { AGENTMUX_AGENT_ID: "codex" } } as any)).toBe("codex");
    });

    it("is empty for a cmd controller and \"Terminal\" otherwise", () => {
        expect(termViewName({ controller: "cmd" } as any)).toBe("");
        expect(termViewName({} as any)).toBe("Terminal");
        expect(termViewName(undefined)).toBe("Terminal");
        expect(termViewName({ "cmd:env": { AGENTMUX_AGENT_ID: "terminal" } } as any)).toBe("Terminal");
    });
});

// xterm's WebGL renderer paints a dim (SGR 2) cell with the RGB of theme.background and ignores its alpha, so a
// transparent background must still carry the theme's own colour, or a pane note draws on a black band in a light theme.
describe("clearTerminalBackground", () => {
    it("keeps the colour and drops the alpha", () => {
        expect(clearTerminalBackground("#eff1f5")).toBe("#eff1f500");
        expect(clearTerminalBackground("#EFF1F5CC")).toBe("#eff1f500");
        expect(clearTerminalBackground("rgb(255, 252, 240)")).toBe("#fffcf000");
    });

    it("falls back to black when there is no readable colour", () => {
        expect(clearTerminalBackground(undefined)).toBe("#00000000");
        expect(clearTerminalBackground("not-a-colour")).toBe("#00000000");
    });

    it("gives computeTheme a clear background in the theme's colour, with and without terminal transparency", () => {
        const config = { termthemes: { t: { background: "#fafafa", foreground: "#101010" } } } as unknown as FullConfigType;
        for (const transparency of [0, 0.5]) {
            const [theme, bgcolor] = computeTheme(config, "t", transparency);
            expect(theme.background).toBe("#fafafa00");
            expect(bgcolor).toBe(transparency === 0 ? "#fafafa" : "#fafafa80");
        }
    });

    it("keeps every shipped palette's own colour, none of them black by default", () => {
        const scss = readFileSync(resolve(__dirname, "../../themes/omarchy/_generated.scss"), "utf8");
        const colours = [...scss.matchAll(/--term-background:\s*(#[0-9a-fA-F]{6});/g)].map((m) => m[1].toLowerCase());
        expect(colours.length).toBeGreaterThan(20);
        for (const colour of colours) expect(clearTerminalBackground(colour)).toBe(`${colour}00`);
    });
});
