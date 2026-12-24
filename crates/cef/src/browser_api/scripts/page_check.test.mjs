// @vitest-environment jsdom
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// page_check.js, what hibernation.rs asks a page before putting it to sleep.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeEach, describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "page_check.js"), "utf8");
// As the host runs it: the script called with whether the person has typed here.
const check = (typed) => new Function(`return (${src}
)(${typed});`)();

beforeEach(() => {
    document.body.innerHTML = "";
});

/** A textarea whose default moved along with its value, as a page that keeps its fields in step leaves it. */
const inStep = (text) => {
    document.body.innerHTML = "<textarea></textarea>";
    const box = document.querySelector("textarea");
    box.value = text;
    box.defaultValue = text;
    return box;
};

describe("page_check: what sleeping a page would lose", () => {
    it("counts text the person typed although the default moved with it", () => {
        inStep("a long reply");
        expect(check(true).edited).toBe(true);
    });

    it("does not count a field's own starting text on a page nobody typed in", () => {
        inStep("search");
        expect(check(false).edited).toBe(false);
    });

    it("counts a value that differs from its default, typed or not", () => {
        document.body.innerHTML = '<input value="a">';
        document.querySelector("input").value = "b";
        expect(check(false).edited).toBe(true);
    });

    it("counts a rich-text editor the focus has left, once the person has typed", () => {
        document.body.innerHTML = '<div contenteditable="true">draft</div>';
        expect(check(true).edited).toBe(true);
        expect(check(false).edited).toBe(false);
    });

    it("has nothing to lose in empty fields, checkboxes and read-only text", () => {
        document.body.innerHTML =
            '<input><textarea></textarea><input type="checkbox" value="on" checked><input readonly value="id-1">';
        expect(check(true).edited).toBe(false);
    });
});
