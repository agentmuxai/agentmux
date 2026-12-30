// @vitest-environment node
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// click_watch.js and click_seen.js, where act.rs tells a click the page took from one it never received (#47534):
// run as the same text the host sends, on plain objects standing in for the page.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const load = (name) => new Function(`return (${readFileSync(join(here, name), "utf8")});`)();
const watch = load("click_watch.js");
const seen = load("click_seen.js");

// A window that keeps its listeners, and an element in its document.
function page(visibilityState = "visible", size = { innerWidth: 1280, innerHeight: 720 }) {
    const listeners = new Map();
    const win = {
        ...size,
        addEventListener: (t, f, capture) => {
            if (capture !== true) throw new Error("the watch must listen in the capture phase");
            listeners.set(t, [...(listeners.get(t) ?? []), f]);
        },
        removeEventListener: (t, f) => listeners.set(t, (listeners.get(t) ?? []).filter((g) => g !== f)),
    };
    win.top = win;
    const el = { tagName: "BUTTON", ownerDocument: { defaultView: win, visibilityState } };
    // An event as the page dispatches it: `path` from what it hit out to the window, the element by default.
    const fire = (t, path = [el], more = {}) => {
        const got = { prevented: false, stopped: false };
        const event = {
            type: t,
            composedPath: () => path,
            preventDefault: () => (got.prevented = true),
            stopImmediatePropagation: () => (got.stopped = true),
            ...more,
        };
        (listeners.get(t) ?? []).forEach((f) => f(event));
        return got;
    };
    const count = () => [...listeners.values()].reduce((n, l) => n + l.length, 0);
    return { win, el, fire, count };
}

describe("click_watch.js", () => {
    it("says a page that is not shown is hidden and listens to nothing", () => {
        const p = page("hidden");
        expect(watch.call(p.el)).toEqual({ hidden: true });
        expect(p.count()).toBe(0);
    });

    it("says a shown page whose window has no size is unsized, with its size, and listens to nothing", () => {
        for (const [w, h] of [[0, 0], [0, 600], [800, 0]]) {
            const p = page("visible", { innerWidth: w, innerHeight: h });
            expect(watch.call(p.el)).toEqual({ hidden: false, unsized: true, width: w, height: h });
            expect(p.count()).toBe(0);
        }
    });

    it("measures a frame by the page's own window: a frame with no size yet is clicked as before", () => {
        const p = page("visible", { innerWidth: 0, innerHeight: 0 });
        p.win.top = { another: "window" };
        expect(watch.call(p.el)).toEqual({ hidden: false });
        expect(p.count()).toBe(5);
    });

    it("listens for the five mouse events on a page that is shown", () => {
        const p = page();
        expect(watch.call(p.el)).toEqual({ hidden: false });
        expect(p.count()).toBe(5);
    });

    it("replaces an earlier watch instead of stacking a second one", () => {
        const p = page();
        watch.call(p.el);
        watch.call(p.el);
        expect(p.count()).toBe(5);
    });
});

describe("click_seen.js", () => {
    it("reads zero for a click the page did not receive, and keeps watching until the last look", () => {
        const p = page();
        watch.call(p.el);
        expect(seen.call(p.el, false)).toEqual({ seen: 0, stray: 0, held: false, hit: null });
        expect(p.count()).toBe(5);
        expect(seen.call(p.el, true)).toEqual({ seen: 0, stray: 0, held: false, hit: null });
        expect(p.count()).toBe(0);
    });

    it("counts the events a click delivers and then stops listening", () => {
        const p = page();
        watch.call(p.el);
        for (const t of ["pointerdown", "mousedown", "mouseup", "click"]) p.fire(t);
        expect(seen.call(p.el, false)).toEqual({ seen: 4, stray: 0, held: false, hit: null });
        expect(p.count()).toBe(0);
    });

    it("counts a click that only some of the events reached", () => {
        const p = page();
        watch.call(p.el);
        p.fire("click");
        expect(seen.call(p.el, false)).toEqual({ seen: 1, stray: 0, held: false, hit: null });
    });

    it("answers null when no watch is running, as on a page the click replaced", () => {
        expect(seen.call(page().el, false)).toEqual({ seen: null });
    });
});

const CLICK = ["pointerdown", "mousedown", "pointerup", "mouseup", "click"];

describe("click_watch.js: where the click landed", () => {
    const other = { tagName: "LABEL" };
    const click = (p, path, more) => CLICK.map((t) => p.fire(t, path, more));

    it("does not count an event on another element, and names it in general words", () => {
        const p = page();
        watch.call(p.el);
        const got = click(p, [other, {}]);
        expect(got.some((g) => g.prevented || g.stopped)).toBe(false);
        expect(seen.call(p.el, false)).toEqual({ seen: 0, stray: 5, held: false, hit: "a field's label" });
        expect(p.count()).toBe(0);
    });

    it("holds back a guarded click that starts on another element, every event of it", () => {
        const p = page();
        watch.call(p.el, true);
        const got = click(p, [{ tagName: "DIV" }]);
        expect(got.every((g) => g.prevented && g.stopped)).toBe(true);
        expect(seen.call(p.el, false)).toEqual({ seen: 0, stray: 5, held: true, hit: "another element" });
    });

    it("leaves a click that started on the element alone, wherever the rest of it goes", () => {
        const p = page();
        watch.call(p.el, true);
        p.fire("pointerdown");
        const rest = CLICK.slice(1).map((t) => p.fire(t, [other]));
        expect(rest.some((g) => g.prevented || g.stopped)).toBe(false);
        expect(seen.call(p.el, false)).toMatchObject({ seen: 1, held: false });
    });

    it("counts what is inside the element, its labels and what names it", () => {
        const label = { tagName: "LABEL" };
        const name = { tagName: "SPAN" };
        for (const path of [[{ tagName: "SPAN" }, "el"], [label], [{}, name]]) {
            const p = page();
            p.el.labels = [label];
            p.el.getAttribute = (a) => (a === "aria-labelledby" ? "n" : null);
            p.el.getRootNode = () => ({ getElementById: (id) => (id === "n" ? name : null) });
            watch.call(p.el, true);
            const got = click(p, path.map((n) => (n === "el" ? p.el : n)));
            expect(got.some((g) => g.prevented)).toBe(false);
            expect(seen.call(p.el, false)).toMatchObject({ seen: 5, stray: 0 });
        }
    });

    it("counts what stands for the element, and the very element the measured point hit", () => {
        const box = { tagName: "DIV" };
        const around = { tagName: "FORM" };
        const p = page();
        watch.call(p.el, true);
        p.win.__amxClickWatch.within = box;
        p.win.__amxClickWatch.exact = around;
        p.fire("pointerdown", [{}, box]);
        p.fire("mousedown", [around]);
        // Something else inside `around` is not the element.
        p.fire("mouseup", [other, around]);
        expect(seen.call(p.el, false)).toMatchObject({ seen: 2, stray: 1 });
    });

    it("counts an element in a closed shadow tree by the host the event shows", () => {
        const host = { tagName: "X-FORM", getRootNode: () => ({}) };
        const p = page();
        p.el.getRootNode = () => ({ host });
        watch.call(p.el, true);
        expect(p.fire("pointerdown", [host]).prevented).toBe(false);
        expect(seen.call(p.el, false)).toMatchObject({ seen: 1 });
    });

    it("leaves a click the page's own script made", () => {
        const p = page();
        watch.call(p.el, true);
        expect(p.fire("click", [other], { isTrusted: false }).prevented).toBe(false);
        expect(seen.call(p.el, false)).toMatchObject({ seen: 0, stray: 0 });
    });

    it("stops listening by itself, so a watch nobody reads cannot hold the person's clicks", () => {
        const p = page();
        watch.call(p.el, true);
        p.win.__amxClickWatch.until = Date.now() - 1;
        expect(p.fire("pointerdown", [other]).prevented).toBe(false);
        expect(p.count()).toBe(0);
    });
});
