// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// scrollers.js, how scroll.rs finds what scrolls under the wheel or around an element: run as the same text the
// host sends. jsdom has no layout, so sizes and the element at a point are given.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { JSDOM } from "jsdom";
import { beforeEach, describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "scrollers.js"), "utf8");
let document, scrollers;

/** Gives `el` a box and the size of what is in it. */
function sized(el, { box, content }) {
    for (const [k, value] of Object.entries({ clientWidth: box[0], clientHeight: box[1], scrollWidth: content[0], scrollHeight: content[1] })) {
        Object.defineProperty(el, k, { value, configurable: true });
    }
    return el;
}
const TALL = { box: [300, 400], content: [300, 2000] };
const byId = (id) => document.getElementById(id);
const ids = (found) => found.boxes.map((b) => b.id);

beforeEach(() => {
    const { window } = new JSDOM(
        `<main id="outer" style="overflow-y:auto"><div id="list" style="overflow-y:scroll"><p id="row">x</p></div></main><iframe id="f"></iframe>`
    );
    document = window.document;
    Object.defineProperty(document, "scrollingElement", { value: document.documentElement });
    document.elementFromPoint = () => byId("row");
    scrollers = new Function("document", "getComputedStyle", `return (${src});`)(document, (e) => window.getComputedStyle(e));
});

describe("scrollers: what scrolls on its own", () => {
    it("lists the parts under the point, nearest first", () => {
        sized(byId("outer"), TALL);
        sized(byId("list"), TALL);
        const found = scrollers.call(null, 10, 10);
        expect(ids(found)).toEqual(["list", "outer"]);
        expect(found.frame).toBe(false);
    });

    it("starts from the element it is run on", () => {
        sized(byId("outer"), TALL);
        sized(byId("list"), TALL);
        document.elementFromPoint = () => null;
        expect(ids(scrollers.call(byId("outer")))).toEqual(["outer"]);
        expect(ids(scrollers.call(null, 1, 1))).toEqual([]);
    });

    it("leaves out a part with nothing more to show, and one that is only cut off", () => {
        sized(byId("list"), { box: [300, 400], content: [300, 400] });
        sized(byId("outer"), TALL).style.overflowY = "hidden";
        expect(ids(scrollers.call(null, 10, 10))).toEqual([]);
    });

    it("finds a part that scrolls sideways only", () => {
        sized(byId("list"), { box: [300, 400], content: [900, 400] }).style.overflowX = "auto";
        expect(ids(scrollers.call(null, 10, 10))).toEqual(["list"]);
    });

    it("leaves out the page and a body that scrolls as the page, and keeps a body that scrolls on its own", () => {
        sized(document.documentElement, TALL);
        sized(document.body, TALL).id = "body";
        document.body.style.overflowY = "auto";
        expect(ids(scrollers.call(null, 10, 10))).toEqual([]);
        document.documentElement.style.overflowY = "hidden";
        expect(ids(scrollers.call(null, 10, 10))).toEqual(["body"]);
    });

    it("looks through a shadow root, from the inside out", () => {
        const shadow = byId("row").attachShadow({ mode: "open" });
        shadow.innerHTML = `<div id="deep" style="overflow-y:auto"><b id="leaf">x</b></div>`;
        shadow.elementFromPoint = () => shadow.getElementById("leaf");
        sized(shadow.getElementById("deep"), TALL);
        sized(byId("outer"), TALL);
        expect(ids(scrollers.call(null, 10, 10))).toEqual(["deep", "outer"]);
    });

    it("says when the point is in a frame", () => {
        document.elementFromPoint = () => byId("f");
        expect(scrollers.call(null, 10, 10)).toEqual({ frame: true, boxes: [] });
    });
});
