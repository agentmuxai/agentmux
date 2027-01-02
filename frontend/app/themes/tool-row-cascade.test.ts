// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The mixed colours of a tool row have to win: an older rule of higher specificity keeps the raw hue, which the
 * contrast test can't see (it reads the shares). Resolves each element's `color` against the compiled stylesheet.
 */
import { fileURLToPath } from "node:url";
import { JSDOM } from "jsdom";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const file = new URL("../view/agent/styles/_document-nodes.scss", import.meta.url);
const css = sass.compile(fileURLToPath(file), { loadPaths: [fileURLToPath(new URL("../..", import.meta.url))] }).css;
const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].flatMap(([, selectors, body]) => {
    const color = body.match(/(?:^|;)\s*color:\s*([^;]+)/)?.[1].trim();
    return color ? selectors.split(/,\s*\n/).map((selector) => ({ selector: selector.trim(), color })) : [];
});
const specificity = (selector: string) => selector.match(/\.[\w-]+|\[[^\]]*\]|:(?!not|has|root|is|where)[\w-]+/g)?.length ?? 0;

/** The `color` the cascade gives the element marked `data-probe`, in a tool block of the given classes. */
function colorOf(blockClasses: string, inner: string): string | undefined {
    const { document } = new JSDOM(
        `<html data-theme-polarity="light"><body><div class="agent-view"><div class="agent-tool-block ${blockClasses}" data-tool="bash">` +
            `<div class="agent-tool-summary">${inner}</div></div></div></body></html>`
    ).window;
    const el = document.querySelector("[data-probe]")!;
    let winner: { color: string; rank: number } | undefined;
    for (const { selector, color } of rules) {
        let matches = false;
        try {
            matches = el.matches(selector);
        } catch {
            continue; // A selector jsdom can't read (a pseudo-element) styles no probe.
        }
        const rank = specificity(selector);
        if (matches && (!winner || rank >= winner.rank)) winner = { color, rank };
    }
    return winner?.color;
}

const span = (cls: string) => `<span data-probe class="${cls}"></span>`;

describe("tool row colours", () => {
    // Output, code and diffs keep their own colours, which only read on the surface they had before the backdrop: the
    // body keeps that surface, and no shade lies under it (a see-through pane would show it through).
    it("keeps an opened call's body off the backdrop", () => {
        const rule = (selector: string) => css.split("}").find((r) => r.trim().startsWith(`${selector} {`)) ?? "";
        expect(rule(".agent-view .agent-tool-block .agent-tool-panel")).toContain(
            "background: color-mix(in srgb, var(--main-text-color) 4%, var(--main-bg-color))"
        );
        expect(rule(".agent-view .agent-tool-block")).not.toContain("background:");
        expect(rule(".agent-view .agent-tool-block > .agent-tool-summary")).toContain("--tool-shade-share");
    });

    it.each([
        ["success", span("agent-tool-status-icon")],
        ["failed", span("agent-tool-status-icon")],
        ["running", span("agent-tool-status-icon")],
        ["success", span("agent-tool-file-link")],
        ["success", span("agent-tool-name")],
        ["success", `<span class="agent-shell-inline">${span("sh-program")}</span>`],
        ["running", span("agent-tool-live-tail")],
        ["success", span("agent-tool-result-pill pill-exit-ok")],
        ["failed", span("agent-tool-result-pill pill-exit-err")],
        ["success", span("agent-tool-result-pill pill-edited")],
        ["success", span("agent-tool-result-pill pill-files")],
        ["success", span("agent-tool-result-pill pill-agent")],
    ])("mixes the colour in a %s block: %s", (block, inner) => {
        expect(colorOf(block, inner)).toMatch(/^color-mix\(/);
    });
});
