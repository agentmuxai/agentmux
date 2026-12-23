// @vitest-environment node
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// click_point.js, where act.rs clicks an element and why it won't: run as the same text the host sends, on
// plain objects standing in for the page (jsdom has no layout, so rects, clipping and hit-testing are given).

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "click_point.js"), "utf8");
const run = new Function(`return (${src});`)();
// The page's words come out between \u0001 and \u0002 for the host to mask; read the answer without them.
const clickPoint = { call: (el) => { const got = run.call(el); return got && got.error ? { ...got, error: got.error.replace(/[\u0001\u0002]/g, "") } : got; } };
const marked = (el) => run.call(el).error;

const rect = (left, top, right, bottom) => ({ left, top, right, bottom, width: right - left, height: bottom - top });

// A page `vw` x `vh`; `topmost(x, y, els)` says what a click at a point lands on (default: the element whose
// rect holds it, the innermost last).
function page({ vw = 800, vh = 600, topmost } = {}) {
    const els = [];
    const win = {
        innerWidth: vw,
        innerHeight: vh,
        // `extra` maps an element to more computed style (opacity, visibility); `display` to its display value.
        extra: new Map(),
        display: new Map(),
        getComputedStyle: e => ({
            overflowX: e.overflow || "visible",
            overflowY: e.overflow || "visible",
            position: e.position || "static",
            transform: "none",
            perspective: "none",
            filter: "none",
            display: win.display.get(e) || "block",
            ...(win.extra.get(e) || {}),
        }),
    };
    const doc = {
        defaultView: win,
        body: {},
        documentElement: {},
        elementFromPoint: (x, y) => {
            if (topmost) return topmost(x, y, els);
            const holds = els.filter(e => {
                const r = e.getBoundingClientRect();
                return x >= r.left && x < r.right && y >= r.top && y < r.bottom;
            });
            return holds[holds.length - 1] || null;
        },
    };
    const el = (tag, r, opts = {}) => {
        if (tag === "body") doc.body = undefined;
        const e = {
            tagName: tag.toUpperCase(),
            ownerDocument: doc,
            parentElement: opts.parent || null,
            parentNode: opts.parent || null,
            overflow: opts.overflow,
            position: opts.position,
            innerText: opts.text || "",
            labels: opts.labels || [],
            control: opts.control || null,
            getAttribute: k => (opts.attrs && opts.attrs[k]) ?? null,
            assignedSlot: opts.assignedSlot || null,
            host: opts.host || null,
            getRootNode: () => ({ getElementById: id => els.find(c => c.id === id) || null }),
            id: opts.id || "",
            getClientRects: () => (opts.noBox ? [] : [r]),
            contains: n => {
                for (let x = n; x; x = x.parentNode) if (x === e) return true;
                return false;
            },
            matches: () => false,
            querySelectorAll: sel =>
                els.filter(c => c !== e && e.contains(c) && (sel === "*" || (c.tagName === "INPUT" && /^(checkbox|radio|file)$/.test(c.type)))),
            getBoundingClientRect: () => r,
            scrollIntoView: () => {},
        };
        if (tag === "body") doc.body = e;
        els.push(e);
        return e;
    };
    return { el, doc, win };
}

describe("click_point: where the click goes", () => {
    it("tells the click watch what the measured point hit, or what stands for the element", () => {
        const direct = page();
        const b = direct.el("button", rect(100, 100, 200, 140));
        direct.win.__amxClickWatch = {};
        clickPoint.call(b);
        expect(direct.win.__amxClickWatch).toEqual({ within: null, exact: b });

        const drawn = page();
        const label = drawn.el("label", rect(10, 10, 50, 30));
        const box = drawn.el("input", rect(0, 0, 0, 0), { noBox: true, labels: [label] });
        box.type = "checkbox";
        drawn.win.__amxClickWatch = {};
        clickPoint.call(box);
        expect(drawn.win.__amxClickWatch).toEqual({ within: label, exact: null });
    });

    it("clicks the centre of an element that is in view", () => {
        const { el } = page();
        const b = el("button", rect(100, 100, 200, 140));
        expect(clickPoint.call(b)).toEqual({ x: 150, y: 120 });
    });

    it("clicks the centre of the part that is on screen when the element is cut by the viewport", () => {
        const { el } = page();
        const b = el("button", rect(100, -60, 200, 40));
        expect(clickPoint.call(b)).toEqual({ x: 150, y: 20 });
    });

    it("clicks a part that is not covered when the centre is", () => {
        // A sticky bar covers the lower half of the button.
        const { el } = page({
            topmost: (x, y, els) => (y >= 120 ? els[1] : els[0]),
        });
        const b = el("button", rect(100, 100, 200, 140));
        el("div", rect(0, 120, 800, 160), { text: "Cookies" });
        const got = clickPoint.call(b);
        expect(got.y).toBeLessThan(120);
        expect(got.x).toBeGreaterThanOrEqual(100);
    });

    it("counts a click on something inside the element, or the element inside what it hit, as a click on it", () => {
        const { el } = page();
        const b = el("button", rect(100, 100, 200, 140));
        el("span", rect(100, 100, 200, 140), { parent: b });
        expect(clickPoint.call(b)).toEqual({ x: 150, y: 120 });
    });

    it("counts a click on the label of a checkbox drawn over it as a click on the checkbox", () => {
        const { el } = page();
        const label = el("label", rect(100, 100, 300, 140));
        const box = el("input", rect(100, 100, 120, 140), { labels: [label] });
        box.type = "checkbox";
        // The label is above the transparent input.
        const spans = el("span", rect(100, 100, 300, 140), { parent: label });
        expect(clickPoint.call(box)).toEqual({ x: 110, y: 120 });
        expect(spans).toBeTruthy();
    });
});

describe("click_point: a label's own input is related to it, not something covering it", () => {
    it("counts a click on a label's own input, named by `for` rather than nesting, as a click on the label", () => {
        // A toggle switch: the native input sits as a sibling of the label it is `for`, positioned over it by
        // CSS. click_point.js can't see the `for` relationship by walking the DOM, only HTMLLabelElement.control.
        const { el } = page({ topmost: (x, y, els) => els[1] });
        const label = el("label", rect(100, 100, 300, 140), { text: "Notifications" });
        const input = el("input", rect(100, 100, 300, 140));
        label.control = input;
        expect(clickPoint.call(label)).toEqual({ x: 200, y: 120 });
    });

    it("still reports an unrelated covering element over a label, even with no control set", () => {
        const { el } = page({ topmost: (x, y, els) => els[1] });
        const label = el("label", rect(100, 100, 300, 140), { text: "Terms" });
        el("div", rect(0, 0, 800, 200), { text: "Banner" });
        expect(clickPoint.call(label).error).toContain('<label "Terms"> is covered by <div "Banner">');
    });
});

describe("click_point: a click that can't land says why", () => {
    it("says how far below the view the element is", () => {
        const { el } = page({ vh: 600 });
        const b = el("button", rect(100, 900, 200, 940), { text: "Save" });
        const got = clickPoint.call(b);
        expect(got.error).toContain("not clicked");
        expect(got.error).toContain('<button "Save"> is outside the visible area by 300 px');
        expect(got.error).toContain("Browser zoom");
    });

    it("says how far to the right of the view it is", () => {
        const { el } = page({ vw: 800 });
        const b = el("button", rect(1000, 100, 1100, 140));
        expect(clickPoint.call(b).error).toContain("outside the visible area by 200 px");
    });

    it("names the container that clips it", () => {
        const { el } = page();
        const dialog = el("div", rect(0, 0, 400, 100), { overflow: "hidden", text: "Terms" });
        const b = el("button", rect(100, 300, 200, 340), { parent: dialog, text: "Accept" });
        const got = clickPoint.call(b);
        expect(got.error).toContain('<button "Accept"> is cut off by <div "Terms">');
    });

    it("names what covers it when every point is covered", () => {
        const { el } = page({ topmost: (x, y, els) => els[1] });
        const b = el("button", rect(100, 100, 200, 140), { text: "Buy" });
        el("div", rect(0, 0, 800, 200), { text: "Sticky header" });
        expect(clickPoint.call(b).error).toContain('<button "Buy"> is covered by <div "Sticky header">');
    });

    it("clicks a button whose own label span is what the click lands on", () => {
        const { el } = page({ topmost: (x, y, els) => els[1] });
        const b = el("button", rect(100, 100, 200, 140), { text: "View product details" });
        el("span", rect(110, 110, 190, 130), { parent: b, text: "View product details" });
        expect(clickPoint.call(b)).toEqual({ x: 150, y: 120 });
    });

    it("clicks a button whose label span is slotted into it from outside its shadow tree", () => {
        // The button is in a component's shadow tree; the label span is the component's own child, slotted in.
        const { el } = page({ topmost: (x, y, els) => els[3] });
        const host = el("fluent-button", rect(100, 100, 200, 140), { text: "Add Entra application" });
        const shadow = { parentNode: null, host };
        const b = el("button", rect(100, 100, 200, 140), { text: "Add Entra application" });
        b.parentNode = shadow;
        const slot = el("slot", rect(100, 100, 200, 140));
        slot.parentNode = b;
        el("span", rect(110, 110, 190, 130), { parent: host, text: "Add Entra application", assignedSlot: slot });
        expect(clickPoint.call(b)).toEqual({ x: 150, y: 120 });
    });

    it("clicks a button whose words are a span the page names with aria-labelledby", () => {
        const { el } = page({ topmost: (x, y, els) => els[1] });
        const b = el("button", rect(100, 100, 200, 140), { attrs: { "aria-labelledby": "lbl" } });
        el("span", rect(100, 100, 200, 140), { id: "lbl", text: "Start update" });
        expect(clickPoint.call(b)).toEqual({ x: 150, y: 120 });
    });

    it("still refuses a sibling that is not the target's own label, and a slotted node of another component", () => {
        const { el } = page({ topmost: (x, y, els) => els[els.length - 1] });
        const b = el("button", rect(100, 100, 200, 140), { text: "Buy" });
        const other = el("div", rect(0, 0, 800, 200));
        const slot = el("slot", rect(0, 0, 800, 200), { parent: other });
        el("span", rect(0, 0, 800, 200), { text: "Sale ends today", assignedSlot: slot });
        expect(clickPoint.call(b).error).toContain('<button "Buy"> is covered by <span "Sale ends today">');
    });

    it("names nothing when the point hits nothing", () => {
        const { el } = page({ topmost: () => null });
        const b = el("button", rect(100, 100, 200, 140));
        expect(clickPoint.call(b).error).toContain("nothing at <button>");
    });

    it("says an element with a box of no size is 0 x 0", () => {
        const { el } = page();
        const b = el("button", rect(0, 0, 0, 0));
        expect(clickPoint.call(b)).toEqual({ error: "the element is not visible: it is 0 x 0 on the page" });
    });

    it("says an element with no box at all is not displayed, and names whether it is the element or what is around it", () => {
        const { el, win } = page();
        const wrap = el("div", rect(0, 0, 0, 0));
        const b = el("button", rect(0, 0, 0, 0), { parent: wrap });
        b.getClientRects = () => [];
        win.display = new Map([[wrap, "none"]]);
        expect(clickPoint.call(b).error).toBe("the element is not visible: it is inside something that is not displayed (display: none)");
        win.display = new Map([[b, "none"]]);
        expect(clickPoint.call(b).error).toBe("the element is not visible: it is not displayed (display: none)");
        win.display = new Map();
        expect(clickPoint.call(b).error).toBe("the element is not visible: it or something around it is not displayed (display: none)");
    });
});

describe("click_point: a cover nobody can see", () => {
    // `style(e)` gives what getComputedStyle adds for an element: the opacity, visibility and the rest.
    const covered = (cover, style = {}) => {
        const { el, win } = page({ topmost: (x, y, els) => els[1] });
        win.extra = new Map();
        const b = el("button", rect(100, 100, 200, 140), { text: "Search" });
        const c = el("span", rect(0, 0, 800, 200), cover);
        win.extra.set(c, style);
        return { b, c, win, el };
    };

    it("says a cover with opacity 0 takes the mouse although nobody sees it, and names the keyboard way out", () => {
        const { b } = covered({ text: "Articles of incorporation" }, { opacity: "0" });
        const e = clickPoint.call(b).error;
        expect(e).toContain('<button "Search"> is covered by <span "Articles of incorporation">, which nobody can see (opacity 0)');
        expect(e).toContain("Browser focus");
        expect(e).toContain("Browser key");
    });

    it("sees through an ancestor with opacity 0, or visibility hidden", () => {
        const { el, win } = page({ topmost: (x, y, els) => els[2] });
        win.extra = new Map();
        const b = el("button", rect(100, 100, 200, 140), { text: "Go" });
        const panel = el("div", rect(0, 0, 800, 200));
        const text = el("span", rect(0, 0, 800, 200), { parent: panel, text: "Old tab" });
        win.extra.set(panel, { visibility: "hidden" });
        expect(clickPoint.call(b).error).toContain("which nobody can see (visibility: hidden)");
        win.extra.set(panel, { opacity: "0" });
        expect(clickPoint.call(b).error).toContain("which nobody can see (opacity 0)");
        expect(text).toBeTruthy();
    });

    it("sees the text of an inactive tab panel (hidden, or aria-hidden on a tabpanel) as unseen", () => {
        const { el } = page({ topmost: (x, y, els) => els[2] });
        const b = el("button", rect(100, 100, 200, 140), { text: "Search" });
        const panel = el("div", rect(0, 0, 800, 200));
        panel.hasAttribute = a => a === "hidden";
        el("span", rect(0, 0, 800, 200), { parent: panel, text: "Other tab" });
        expect(clickPoint.call(b).error).toContain("which nobody can see (hidden)");
        panel.hasAttribute = () => false;
        panel.getAttribute = a => (a === "role" ? "tabpanel" : a === "aria-hidden" ? "true" : null);
        expect(clickPoint.call(b).error).toContain("which nobody can see (in a tab panel that is not showing)");
    });

    it("keeps naming a cover people can see, and does not take aria-hidden alone for unseen", () => {
        const { el } = page({ topmost: (x, y, els) => els[1] });
        const b = el("button", rect(100, 100, 200, 140), { text: "Buy" });
        const banner = el("div", rect(0, 0, 800, 200), { text: "Sticky header" });
        banner.getAttribute = a => (a === "aria-hidden" ? "true" : null);
        const e = clickPoint.call(b).error;
        expect(e).toContain('<button "Buy"> is covered by <div "Sticky header">');
        expect(e).not.toContain("nobody can see");
    });

    it("reports a visible cover in preference to an invisible one at another point", () => {
        const { el, win } = page({ topmost: (x, y, els) => (y < 120 ? els[1] : els[2]) });
        win.extra = new Map();
        const b = el("button", rect(100, 100, 200, 140), { text: "Pay" });
        const ghost = el("span", rect(0, 0, 800, 120), { text: "Ghost" });
        el("div", rect(0, 120, 800, 200), { text: "Banner" });
        win.extra.set(ghost, { opacity: "0" });
        expect(clickPoint.call(b).error).toContain('<button "Pay"> is covered by <div "Banner">');
    });

    it("still clicks at a point the invisible cover does not hold", () => {
        const { el, win } = page({ topmost: (x, y, els) => (x < 150 ? els[1] : els[0]) });
        win.extra = new Map();
        const b = el("button", rect(100, 100, 200, 140), { text: "Search" });
        const ghost = el("span", rect(0, 0, 150, 200));
        win.extra.set(ghost, { opacity: "0" });
        const got = clickPoint.call(b);
        expect(got.x).toBeGreaterThanOrEqual(150);
    });
});

describe("click_point: what can clip an element", () => {
    it("does not clip a fixed element by an ancestor that is smaller than it", () => {
        const { el } = page();
        const wrapper = el("div", rect(0, 0, 100, 50), { overflow: "hidden" });
        const modalButton = el("button", rect(300, 200, 400, 240), { parent: wrapper, position: "fixed" });
        expect(clickPoint.call(modalButton)).toEqual({ x: 350, y: 220 });
    });

    it("does not clip by the body's own overflow, which is the viewport", () => {
        const { el } = page();
        const body = el("body", rect(0, 0, 800, 100), { overflow: "hidden" });
        const b = el("button", rect(100, 300, 200, 340), { parent: body });
        expect(clickPoint.call(b)).toEqual({ x: 150, y: 320 });
    });

    it("clips an absolute element only at its containing block, not at a static ancestor between", () => {
        const { el } = page();
        const block = el("div", rect(0, 0, 800, 600), { position: "relative" });
        const staticBox = el("div", rect(0, 0, 100, 50), { parent: block, overflow: "hidden" });
        const popup = el("button", rect(300, 200, 400, 240), { parent: staticBox, position: "absolute" });
        expect(clickPoint.call(popup)).toEqual({ x: 350, y: 220 });
    });

    it("clips an absolute element at a positioned ancestor that cuts it", () => {
        const { el } = page();
        const block = el("div", rect(0, 0, 400, 100), { position: "relative", overflow: "hidden", text: "Panel" });
        const popup = el("button", rect(100, 300, 200, 340), { parent: block, position: "absolute" });
        expect(clickPoint.call(popup).error).toContain('is cut off by <div "Panel">');
    });

    it("clicks a sub-pixel wide element that is in view at its centre", () => {
        const { el } = page();
        const line = el("button", rect(100, 100, 100.6, 130));
        const got = clickPoint.call(line);
        expect(got.x).toBeCloseTo(100.3, 5);
        expect(got.y).toBe(115);
    });

    it("does not call an in-view element with no width outside the visible area", () => {
        const { el } = page();
        const line = el("button", rect(100, 100, 100, 130));
        const got = clickPoint.call(line);
        expect(got.error).not.toContain("outside the visible area");
    });
});

describe("click_point: the page's words", () => {
    it("sends a long text whole between markers, for the host to mask before it shortens it", () => {
        const { el } = page({ topmost: (x, y, els) => els[1] });
        const b = el("button", rect(100, 100, 200, 140), { text: "Copy" });
        const secret = "Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123";
        el("div", rect(0, 0, 800, 200), { text: secret + " (copy it now)" });
        const e = marked(b);
        expect(e).toContain("\u0001" + secret + " (copy it now)\u0002");
    });
});

describe("click_point: a tick box the page draws itself", () => {
    // A styled tick box: the native input is visually hidden (a pixel wide, clipped), and its label or a
    // wrapper is the box a person sees (the LinkedIn data-download list).
    const hidden = (el, r, opts = {}) => {
        const input = el("input", r, opts);
        input.type = "checkbox";
        return input;
    };

    // The clipped input's pixel is under something else (the page's section); the label or wrapper is hit
    // everywhere else.
    const drawn = tag => {
        const got = page({ topmost: (x, y, els) => (x < 102 && y < 102 ? els.find(e => e.tagName === "SECTION") : els.find(e => e.tagName === tag)) || null });
        got.el("section", rect(0, 0, 800, 600));
        return got;
    };

    it("clicks the label when the visually hidden input is covered by the page behind it", () => {
        // The 1 x 1 input is clipped, so a click at it lands on the label's page, not on the input.
        const { el } = drawn("LABEL");
        const label = el("label", rect(100, 100, 300, 140), { text: "Articles" });
        const input = hidden(el, rect(100, 100, 101, 101), { labels: [label] });
        expect(clickPoint.call(input)).toEqual({ x: 200, y: 120 });
    });

    it("clicks the wrapper when the visually hidden input has no label", () => {
        const { el } = drawn("DIV");
        const wrap = el("div", rect(100, 100, 300, 140), { text: "Articles" });
        const input = hidden(el, rect(100, 100, 101, 101), { parent: wrap });
        expect(clickPoint.call(input)).toEqual({ x: 200, y: 120 });
    });

    it("clicks the wrapper of an input with no box at all (display: none) and no label", () => {
        const { el } = drawn("DIV");
        const wrap = el("div", rect(100, 100, 300, 140), { text: "Articles" });
        const input = hidden(el, rect(0, 0, 0, 0), { parent: wrap, noBox: true });
        expect(clickPoint.call(input)).toEqual({ x: 200, y: 120 });
    });

    it("does not click a wrapper that holds other tick boxes: it can't tell which one the click is for", () => {
        const { el } = drawn("DIV");
        const wrap = el("div", rect(100, 100, 300, 140));
        const input = hidden(el, rect(100, 100, 101, 101), { parent: wrap });
        hidden(el, rect(100, 100, 101, 101), { parent: wrap });
        expect(clickPoint.call(input).error).toBeTruthy();
    });

    it("keeps the direct click when the input itself takes it (a transparent input over the drawn box)", () => {
        const { el } = page({ topmost: (x, y, els) => els.find(e => e.tagName === "INPUT") || null });
        const label = el("label", rect(100, 100, 300, 140), { text: "Articles" });
        const input = hidden(el, rect(100, 100, 130, 130), { labels: [label] });
        expect(clickPoint.call(input)).toEqual({ x: 115, y: 115 });
    });

    it("says why when neither the input nor its label can be clicked", () => {
        const { el } = page({ topmost: () => null });
        const label = el("label", rect(100, 100, 300, 140), { text: "Articles" });
        const input = hidden(el, rect(100, 100, 101, 101), { labels: [label] });
        expect(clickPoint.call(input).error).toBeTruthy();
    });
});
