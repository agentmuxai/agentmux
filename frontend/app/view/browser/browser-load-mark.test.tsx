// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The page-is-loading mark in the nav bar: the blocks alone at 90% opacity, no background of any kind, no click taken; shown
 * while the model loads; and nothing of it drawn over the page (a mark over the native page needs a hole in the page, which
 * showed a square of the pane's colour).
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createSignal } from "solid-js";
import { render } from "@solidjs/testing-library";
import { describe, expect, it } from "vitest";
import { WindowTabDisplayedProvider } from "@/app/workspace/window-tab-visibility";
import { LoadMark } from "./browser-nav-parts";

const dir = join(process.cwd(), "frontend/app/view/browser");
const scss = readFileSync(join(dir, "browser-view.scss"), "utf8");
const rule = (selector: string): string => {
    const start = scss.indexOf(`${selector} {`);
    expect(start, `${selector} in browser-view.scss`).toBeGreaterThan(-1);
    let depth = 0;
    for (let i = scss.indexOf("{", start); i < scss.length; i++) {
        if (scss[i] === "{") depth++;
        if (scss[i] === "}" && --depth === 0) return scss.slice(start, i + 1);
    }
    throw new Error(`unterminated ${selector}`);
};

describe("LoadMark", () => {
    it("is the mark in a slot that is always there, lit while the model loads", () => {
        const [loading, setLoading] = createSignal(false);
        const { container } = render(() => <LoadMark model={{ loadingAtom: loading, answeringAtom: () => false } as never} />);
        const mark = container.querySelector(".browser-load-mark")!;
        expect(mark.querySelector("svg")).not.toBeNull();
        expect(mark.getAttribute("aria-hidden")).toBe("true");
        expect(mark.classList.contains("is-loading")).toBe(false);
        setLoading(true);
        expect(mark.classList.contains("is-loading")).toBe(true);
        setLoading(false);
        expect(mark.classList.contains("is-loading")).toBe(false);
    });

    it("is also lit while an answer to the pane's request is on its way (#49553)", () => {
        const [answering, setAnswering] = createSignal(false);
        const { container } = render(() => <LoadMark model={{ loadingAtom: () => false, answeringAtom: answering } as never} />);
        const mark = container.querySelector(".browser-load-mark")!;
        expect(mark.classList.contains("is-loading")).toBe(false);
        setAnswering(true);
        expect(mark.classList.contains("is-loading")).toBe(true);
        setAnswering(false);
        expect(mark.classList.contains("is-loading")).toBe(false);
    });
});

describe("LoadMark: the blocks turn only while the mark shows", () => {
    it("turns while loading in a visible tab, and not otherwise", () => {
        const [loading, setLoading] = createSignal(false);
        const { container } = render(() => <LoadMark model={{ blockId: "b1", loadingAtom: loading, answeringAtom: () => false } as never} />);
        const mark = container.querySelector(".browser-load-mark")!;
        expect(mark.classList.contains("is-turning")).toBe(false);
        setLoading(true);
        expect(mark.classList.contains("is-turning")).toBe(true);
        setLoading(false);
        expect(mark.classList.contains("is-turning")).toBe(false);
    });

    it("does not turn in a tab the person cannot see, though the model is still loading", () => {
        const [displayed, setDisplayed] = createSignal(true);
        const { container } = render(() => (
            <WindowTabDisplayedProvider value={displayed}>
                <LoadMark model={{ blockId: "b2", loadingAtom: () => true, answeringAtom: () => false } as never} />
            </WindowTabDisplayedProvider>
        ));
        const mark = container.querySelector(".browser-load-mark")!;
        expect(mark.classList.contains("is-turning")).toBe(true);
        setDisplayed(false);
        expect(mark.classList.contains("is-turning")).toBe(false);
        expect(mark.classList.contains("is-loading")).toBe(true);
        setDisplayed(true);
        expect(mark.classList.contains("is-turning")).toBe(true);
    });

    it("pauses the four blocks' animation unless the mark is turning", () => {
        const base = rule(".browser-load-mark");
        expect(base).toMatch(/\.brain-spinner svg rect\s*\{\s*animation-play-state:\s*paused;/);
        expect(base).toMatch(/&\.is-turning \.brain-spinner svg rect\s*\{\s*animation-play-state:\s*running;/);
    });
});

describe("the mark's style", () => {
    it("has no background, takes no clicks, and is 90% opaque while loading", () => {
        const base = rule(".browser-load-mark");
        expect(base).toMatch(/background:\s*none/);
        expect(base).toMatch(/pointer-events:\s*none/);
        expect(base).toMatch(/&\.is-loading\s*\{\s*opacity:\s*0\.9;/);
        expect(base).not.toMatch(/box-shadow|border|background-color|filter/);
    });

    it("gives its slot up in a bar too narrow to hold it, where it would wrap the first row", () => {
        const m = scss.match(/@container browser-nav \(max-width: (\d+)px\) \{\s*\.browser-load-mark \{\s*display: none;/);
        expect(m, "a narrow-bar rule hiding the mark").not.toBeNull();
        // The bar's buttons alone fit in one row down to about 210px; with the mark, about 230px.
        expect(Number(m![1])).toBeGreaterThanOrEqual(232);
    });

    it("is not drawn over the page any more: no corner badge, and the page's overlays are the first-load cover alone", () => {
        expect(scss).not.toContain(".browser-loading-badge");
        const view = readFileSync(join(dir, "browser-view.tsx"), "utf8");
        expect(view).not.toContain("browser-loading-badge");
    });
});
