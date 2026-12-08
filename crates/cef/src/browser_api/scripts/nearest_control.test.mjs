// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// nearest_control.js, where locate.rs turns a point on the page into the control a click there is for:
// run as the same text the host sends, on a real DOM (jsdom).

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeEach, describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "nearest_control.js"), "utf8");
const nearest = new Function(`return (${src});`)();
const find = (el) => nearest.call(el);

beforeEach(() => {
    document.body.innerHTML = "";
});

describe("nearest_control: the control a point is for", () => {
    it("takes the button around a point on its text", () => {
        document.body.innerHTML = `<button id="b"><span id="t">Next</span></button>`;
        expect(find(document.getElementById("t")).id).toBe("b");
    });

    it("takes a label drawn as the box of a tick box", () => {
        document.body.innerHTML = `<label id="l"><input type="checkbox"><span id="box"></span></label>`;
        expect(find(document.getElementById("box")).id).toBe("l");
    });

    it("takes the only tick box around a plain drawn box, which has no label, role or handler", () => {
        document.body.innerHTML = `<div><div id="row"><span id="box"></span><input id="in" type="checkbox"><span>Articles</span></div></div>`;
        expect(find(document.getElementById("box")).id).toBe("in");
    });

    it("takes a radio the same way", () => {
        document.body.innerHTML = `<div id="row"><span id="box"></span><input id="in" type="radio"></div>`;
        expect(find(document.getElementById("box")).id).toBe("in");
    });

    it("does not guess between several tick boxes around the point", () => {
        document.body.innerHTML = `<div id="row"><span id="box"></span><input type="checkbox"><input type="checkbox"></div>`;
        expect(find(document.getElementById("box"))).toBeNull();
    });

    it("never takes the one tick box of the whole page for a point on the page's own text", () => {
        document.body.innerHTML = `<p id="p">Some text</p><input type="checkbox">`;
        expect(find(document.getElementById("p"))).toBeNull();
    });

    it("gives plain text nothing", () => {
        document.body.innerHTML = `<div><p id="p">Hello</p></div>`;
        expect(find(document.getElementById("p"))).toBeNull();
    });
});
