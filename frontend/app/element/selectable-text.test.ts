// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Text a person may want to copy (a URL, an id, a path, an error, a version) is selectable, and Ctrl+C (Cmd+C on macOS)
 * copies it (the operator, 2026-12-08, starting with the browser's HTTP sign-in card). The chrome is `user-select: none`
 * by default, so each surface opts in, through one shared mixin. Read as stylesheet text, like
 * PaneTabStrip.selection-style.test.ts; the live check selects the text in a task dev and presses the shortcut.
 */
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const app = join(here, "..");
const read = (relative: string): string => readFileSync(join(app, relative), "utf8").replace(/\r\n/g, "\n");

/** The text of the first rule whose selector line contains `selector`. */
function rule(css: string, selector: string): string {
    const at = css.indexOf(selector);
    expect(at, `${selector} is in the stylesheet`).toBeGreaterThanOrEqual(0);
    const open = css.indexOf("{", at);
    let depth = 1;
    let i = open + 1;
    while (depth > 0 && i < css.length) {
        if (css[i] === "{") depth++;
        else if (css[i] === "}") depth--;
        i++;
    }
    return css.slice(open + 1, i - 1);
}

/** The declarations of a rule's own body: nested rules removed. */
function ownDeclarations(body: string): string {
    let out = "";
    let depth = 0;
    for (const ch of body) {
        if (ch === "{") depth++;
        else if (ch === "}") depth--;
        else if (depth === 0) out += ch;
    }
    return out;
}

describe("the shared selectable-text mixin", () => {
    const mixin = rule(read("element/_selectable.scss"), "@mixin selectable-text");

    it("makes the words selectable and keeps buttons, summaries and drag handles unselectable", () => {
        expect(ownDeclarations(mixin)).toMatch(/user-select:\s*text/);
        const controls = rule(mixin, "button,");
        expect(controls).toMatch(/user-select:\s*none/);
        for (const control of ["[role=\"button\"]", "summary", "[draggable=\"true\"]"]) {
            expect(mixin, control).toContain(control);
        }
    });
});

describe("the approval windows (the browser's HTTP sign-in card, ssh, credential)", () => {
    const windowChrome = read("element/_approval-window.scss");

    it("select their words by default; only a window that asks for it keeps them unselectable", () => {
        expect(windowChrome).toMatch(/@mixin approval-window\(\$prefix, \$selectable: true\)/);
    });

    it("keep their buttons unselectable", () => {
        expect(windowChrome).toMatch(/button,\s*\[role="button"\]\s*\{\s*user-select:\s*none/);
    });

    it("the credential window does not opt out", () => {
        const css = read("view/credential-approval/credential-approval-window.scss");
        expect(css).toMatch(/approval-window\(credential-approval\)/);
        expect(css).not.toMatch(/\$selectable:\s*false/);
    });
});

describe("the agent pane's cards, panels and banners", () => {
    const css = read("view/agent/styles/_selectable.scss");
    const roots = rule(css, ".agent-view {");

    /** The card roots that hold copyable words; adding a card means adding it here and in _selectable.scss. */
    const CARDS = [
        ".vault-request-card",
        ".agent-request-stack",
        ".pane-request-dock",
        ".agent-question-panel",
        ".agent-decision-panel",
        ".jekt-needs-you-card",
        ".endpoint-notice-card",
        ".agent-notice-card",
        ".agent-spend-card",
        ".agent-disconnected-banner",
        ".agent-remote-banner",
        ".fork-provider-fallback-banner",
        ".agent-model-undone",
        ".btw-overlay",
    ];

    it.each(CARDS)("%s is selectable", (card) => {
        expect(roots).toContain(card);
    });

    it("uses the shared mixin and is loaded by the pane's stylesheet", () => {
        expect(roots).toContain("selectable.selectable-text");
        expect(read("view/agent/agent-view.scss")).toContain('@use "styles/selectable";');
    });

    it("every class in the list is a real card class in some stylesheet", () => {
        const sheets = [
            "block/agent-notice-card.scss",
            "view/agent/components/vault-request-card/vault-request-card.scss",
            "view/agent/pane-requests/pane-requests.scss",
            "view/agent/components/AgentQuestionPanel.scss",
            "view/agent/components/JektNeedsYouCard.scss",
            "view/agent/styles/_decision-panel.scss",
            "view/agent/endpoint-notice-card.scss",
            "view/agent/styles/_spend-card.scss",
            "view/agent/styles/_disconnected-banner.scss",
            "view/agent/styles/_remote-banner.scss",
            "view/agent/styles/_fork-provider-fallback-banner.scss",
            "view/agent/styles/_model-undone.scss",
            "view/agent/styles/_btw.scss",
        ]
            .map(read)
            .join("\n");
        for (const card of CARDS) {
            expect(sheets, card).toContain(card);
        }
    });
});

describe("the status bar's popovers and the other panels with copyable text", () => {
    it.each([
        ["element/popover-frame.scss", "@mixin readout-popover {"],
        ["statusbar/_instance-panel.scss", ".instance-panel {"],
        ["tab/tab.scss", ".tab-context-panel {"],
        ["view/editor/editor-view.scss", ".editor-lsp-status {"],
    ])("%s %s selects its words", (file, selector) => {
        expect(ownDeclarations(rule(read(file), selector))).toMatch(/user-select:\s*text/);
    });
});
