// @vitest-environment node
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// select_option.js, what `select` does on a native <select>, run as the same text the host sends to the page.
// The dropdown and its options are plain objects with the properties the script reads.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "select_option.js"), "utf8");
const selectOption = new Function(`return (${src});`)();

const option = (label, value = label, { group, disabled = false } = {}) => ({
    label,
    text: label,
    value,
    disabled,
    parentElement: group ? { tagName: "OPTGROUP", label: group } : { tagName: "SELECT" },
    matches: () => disabled,
});

function select(options) {
    return {
        tagName: "SELECT",
        disabled: false,
        options,
        selectedIndex: -1,
        get selectedOptions() {
            return [this.options[this.selectedIndex]];
        },
        matches: () => false,
        setAttribute() {},
        dispatchEvent() {},
    };
}

describe("selectOption", () => {
    it("chooses the option by its label, whatever the case", () => {
        const el = select([option("Arkansas", "AR"), option("Kansas", "KS")]);
        expect(selectOption.call(el, "kansas")).toEqual({ ok: true });
        expect(el.selectedIndex).toBe(1);
    });

    it("chooses by value when no label is the text", () => {
        const el = select([option("Arkansas", "AR"), option("Kansas", "KS")]);
        expect(selectOption.call(el, "ks")).toEqual({ ok: true });
        expect(el.selectedIndex).toBe(1);
    });

    it("refuses a label two options have, naming their groups and values, and chooses nothing", () => {
        const el = select([
            option("A", "a1", { group: "Ground floor" }),
            option("B", "b"),
            option("A", "a2", { group: "First floor" }),
        ]);
        const { error } = selectOption.call(el, "A");
        expect(error).toContain('2 options are "A"');
        expect(error).toContain("Ground floor");
        expect(error).toContain("First floor");
        expect(error).toContain('["a1","a2"]');
        expect(el.selectedIndex).toBe(-1);
        // The value tells them apart.
        expect(selectOption.call(el, "a2")).toEqual({ ok: true });
        expect(el.selectedIndex).toBe(2);
    });

    it("takes the one that can be chosen when the other with that label is disabled", () => {
        const el = select([option("A", "a1", { disabled: true }), option("A", "a2")]);
        expect(selectOption.call(el, "A")).toEqual({ ok: true });
        expect(el.selectedIndex).toBe(1);
    });

    it("says so when the only match is disabled, or there is none", () => {
        expect(selectOption.call(select([option("A", "a", { disabled: true })]), "A")).toEqual({
            error: "that option is disabled",
        });
        expect(selectOption.call(select([option("A")]), "Z").error).toContain('no option "Z"');
    });
});
