// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Find in the Editor's Markdown preview: the occurrences of the query in the rendered document are counted, the current
 * one is painted in the strong bucket and the others in the light one (the agent pane's `agent-search-current` and
 * `agent-search`), stepping wraps and scrolls to the match, a closed section around it is opened, and closing takes
 * every highlight back.
 */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setChromeZoomSignal } from "@/app/store/chrome-zoom";
import { DEFAULT_ZOOM } from "@/app/store/zoom-factor";
import { HIGHLIGHT_ALL, HIGHLIGHT_CURRENT } from "@/app/view/agent/search/search-highlights";
import { createPreviewFind, type PreviewFind } from "./editor-preview-find";

class FakeHighlight extends Set<Range> {}

let registry: Map<string, FakeHighlight>;
let scrolled: string[];
let dispose: (() => void) | undefined;

beforeEach(() => {
    registry = new Map();
    scrolled = [];
    vi.stubGlobal("CSS", { highlights: registry });
    vi.stubGlobal("Highlight", FakeHighlight);
    // jsdom has no layout, so no scrollIntoView: note what was asked to be brought into view.
    Element.prototype.scrollIntoView = function (this: Element, arg?: boolean | ScrollIntoViewOptions) {
        scrolled.push(`${this.textContent}|${JSON.stringify(arg)}`);
    };
});

afterEach(() => {
    dispose?.();
    dispose = undefined;
    document.body.innerHTML = "";
    setChromeZoomSignal(DEFAULT_ZOOM);
    vi.unstubAllGlobals();
});

const textsOf = (name: string): string[] => [...(registry.get(name) ?? [])].map((r) => r.toString());

function mount(html: string): { find: PreviewFind; content: HTMLElement } {
    const content = document.createElement("div");
    content.tabIndex = -1;
    content.innerHTML = html;
    document.body.append(content);
    let find!: PreviewFind;
    createRoot((d) => {
        dispose = d;
        find = createPreviewFind();
        find.setContent(content);
    });
    return { find, content };
}

describe("counting and painting", () => {
    it("counts the occurrences, folding case, and starts on the first with the current one in the strong bucket", () => {
        const { find } = mount("<p>Find the FIND and <em>find</em> again</p>");
        find.open();
        find.search("find");
        expect(find.count()).toBe(3);
        expect(find.index()).toBe(0);
        expect(textsOf(HIGHLIGHT_CURRENT)).toEqual(["Find"]);
        expect(textsOf(HIGHLIGHT_ALL)).toEqual(["FIND", "find"]);
    });

    it("says no matches for a query the document does not hold, and paints nothing", () => {
        const { find } = mount("<p>nothing here</p>");
        find.open();
        find.search("zebra");
        expect(find.count()).toBe(0);
        expect(find.index()).toBe(-1);
        expect(textsOf(HIGHLIGHT_CURRENT)).toEqual([]);
        expect(textsOf(HIGHLIGHT_ALL)).toEqual([]);
    });

    it("counts a long document past the agent pane's row cap", () => {
        const { find } = mount(`<p>${"a ".repeat(900)}</p>`);
        find.open();
        find.search("a");
        expect(find.count()).toBe(900);
    });

    it("still counts and steps where the highlight registry is missing", () => {
        vi.stubGlobal("CSS", {});
        const { find } = mount("<p>one two one</p>");
        find.open();
        find.search("one");
        expect(find.count()).toBe(2);
        find.next();
        expect(find.index()).toBe(1);
    });
});

describe("stepping", () => {
    it("moves the current match with next and previous, wraps at both ends, and centres it", () => {
        const { find } = mount("<p>a1</p><p>b</p><p>a2</p><p>a3</p>");
        find.open();
        find.search("a");
        expect(find.count()).toBe(3);
        expect(scrolled.at(-1)).toBe('a1|{"block":"center","inline":"nearest","behavior":"auto"}');
        find.next();
        expect(find.index()).toBe(1);
        expect(textsOf(HIGHLIGHT_CURRENT)).toEqual(["a"]);
        expect(textsOf(HIGHLIGHT_ALL)).toHaveLength(2);
        expect(scrolled.at(-1)).toContain("a2|");
        find.next();
        find.next();
        expect(find.index()).toBe(0);
        find.prev();
        expect(find.index()).toBe(2);
        expect(scrolled.at(-1)).toContain("a3|");
    });

    it("does nothing when there is nothing to step to", () => {
        const { find } = mount("<p>text</p>");
        find.open();
        find.search("zebra");
        find.next();
        find.prev();
        expect(find.index()).toBe(-1);
        expect(scrolled).toEqual([]);
    });

    it("opens a closed section around the match so it can be seen", () => {
        const { find, content } = mount("<details><summary>More</summary><p>hidden word</p></details>");
        const details = content.querySelector("details")!;
        expect(details.open).toBe(false);
        find.open();
        find.search("hidden");
        expect(details.open).toBe(true);
    });
});

describe("closing", () => {
    it("takes every highlight back, forgets the query and gives the keyboard back to the preview", () => {
        const { find, content } = mount("<p>one one</p>");
        find.open();
        find.search("one");
        expect(textsOf(HIGHLIGHT_CURRENT)).toHaveLength(1);
        find.close();
        expect(find.visible()).toBe(false);
        expect(textsOf(HIGHLIGHT_CURRENT)).toEqual([]);
        expect(textsOf(HIGHLIGHT_ALL)).toEqual([]);
        expect(document.activeElement).toBe(content);
        // Opened again, it starts empty rather than showing the old words.
        find.open();
        expect(find.count()).toBe(0);
    });

    it("a quiet close, as when the preview goes away, leaves the keyboard alone", () => {
        const { find, content } = mount("<p>one</p>");
        find.open();
        find.close(true);
        expect(document.activeElement).not.toBe(content);
    });

    it("takes the highlights back when the pane is disposed", () => {
        const { find } = mount("<p>one</p>");
        find.open();
        find.search("one");
        dispose?.();
        dispose = undefined;
        expect(textsOf(HIGHLIGHT_CURRENT)).toEqual([]);
    });
});

describe("a document that changes under the bar", () => {
    it("looks again and keeps its place without scrolling", async () => {
        const { find, content } = mount("<p>one</p><p>one</p>");
        find.open();
        find.search("one");
        find.next();
        expect(find.index()).toBe(1);
        const scrolls = scrolled.length;
        content.insertAdjacentHTML("beforeend", "<p>one</p>");
        await vi.waitFor(() => expect(find.count()).toBe(3));
        expect(find.index()).toBe(1);
        expect(scrolled).toHaveLength(scrolls);
    });
});

describe("zoom and resize", () => {
    it("centres the current match again when chrome zoom changes, and not once the bar is closed", () => {
        const { find } = mount("<p>a1</p><p>a2</p>");
        find.open();
        find.search("a");
        find.next();
        const scrolls = scrolled.length;
        setChromeZoomSignal(1.5);
        expect(scrolled.length).toBe(scrolls + 1);
        expect(scrolled.at(-1)).toContain("a2|");
        find.close();
        setChromeZoomSignal(1.25);
        expect(scrolled.length).toBe(scrolls + 1);
    });

    it("centres the current match again when the Editor's own zoom changes", () => {
        const [zoom, setZoom] = createSignal(1);
        const { find } = mount("<p>a1</p><p>a2</p>");
        find.followZoom(zoom);
        find.open();
        find.search("a");
        find.next();
        const scrolls = scrolled.length;
        setZoom(1.5);
        expect(scrolled.length).toBe(scrolls + 1);
        expect(scrolled.at(-1)).toContain("a2|");
    });

    it("centres the current match again when the preview's box changes, and not when it does not", () => {
        let notify: (() => void) | undefined;
        vi.stubGlobal(
            "ResizeObserver",
            class {
                constructor(cb: ResizeObserverCallback) {
                    notify = () => cb([], this as unknown as ResizeObserver);
                }
                observe(): void {}
                unobserve(): void {}
                disconnect(): void {
                    notify = undefined;
                }
            }
        );
        const { find, content } = mount("<p>a1</p><p>a2</p>");
        let width = 240;
        let height = 160;
        Object.defineProperty(content, "clientWidth", { configurable: true, get: () => width });
        Object.defineProperty(content, "clientHeight", { configurable: true, get: () => height });
        find.open();
        find.search("a");
        find.next();
        const scrolls = scrolled.length;
        notify?.();
        expect(scrolled).toHaveLength(scrolls);
        width = 80;
        notify?.();
        expect(scrolled.length).toBe(scrolls + 1);
        expect(scrolled.at(-1)).toContain("a2|");
    });
});
