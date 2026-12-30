// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// capture_read.js, what capture.rs reads from an element before it goes into the Vault: run as the same text the
// host sends, on a real DOM (jsdom). `marked` says the Vault filled it, so it must not be captured.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeEach, describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "capture_read.js"), "utf8");
const run = new Function(`return (${src});`)();
const ATTR = "data-agentmux-vault";
const read = (node) => run.call(node, ATTR);
const byId = (id) => document.getElementById(id);
/** jsdom has no isContentEditable. */
const editable = (el) => Object.defineProperty(el, "isContentEditable", { value: true });

beforeEach(() => {
    document.body.innerHTML = "";
});

describe("capture_read: what the Vault filled is not read back into the Vault", () => {
    it("says a filled field is marked, in whatever form the page shows its value", () => {
        document.body.innerHTML = `<input id="n" ${ATTR}="1"><select id="s" ${ATTR}="1"><option>03</option></select>`;
        byId("n").value = "4242 4242 4242 4242";
        expect(read(byId("n"))).toEqual({ value: "4242 4242 4242 4242", field: true, marked: true });
        expect(read(byId("s")).marked).toBe(true);
    });

    it("leaves a field with no mark, and an element an earlier capture marked, to be read", () => {
        document.body.innerHTML = `<input id="n" value="sk-new"><code id="c" ${ATTR}="captured">sk-second</code>`;
        expect(read(byId("n"))).toEqual({ value: "sk-new", field: true, marked: false });
        expect(read(byId("c"))).toEqual({ value: "sk-second", field: false, marked: false });
    });

    it("reads a text node as its parent", () => {
        document.body.innerHTML = `<span id="p" ${ATTR}="1">x</span>`;
        expect(read(byId("p").firstChild).marked).toBe(true);
    });

    it("says text inside or around a filled editable box is marked", () => {
        document.body.innerHTML = `<div id="outer"><div id="box" contenteditable ${ATTR}="1"><b id="in">4242</b></div></div>`;
        editable(byId("in"));
        expect(read(byId("in")).marked).toBe(true);
        expect(read(byId("outer")).marked).toBe(true);
    });
});
