// @vitest-environment node
//
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// typed_choice.js, which option of a custom combobox is chosen after typing into it, run as the same text the
// host splices into its option search.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "typed_choice.js"), "utf8");
const typedChoice = new Function(`return (${src});`)();

describe("typedChoice", () => {
    it("takes the option that is the text, not an earlier one that only contains it", () => {
        expect(typedChoice(["Arkansas", "Kansas"], "Kansas")).toBe(1);
        expect(typedChoice(["South Sudan", "Sudan"], " sudan ")).toBe(1);
    });

    it("takes a longer label only when it is the only one that contains the text", () => {
        expect(typedChoice(["United States of America"], "United States")).toBe(0);
        expect(typedChoice(["Guernsey", "Germany (DE)"], "germany")).toBe(1);
        expect(typedChoice(["Arkansas", "Kansas City"], "Kansas")).toBe(-1);
    });

    it("chooses nothing when no label has the text, or there is no text", () => {
        expect(typedChoice(["France"], "Kansas")).toBe(-1);
        expect(typedChoice([], "Kansas")).toBe(-1);
        expect(typedChoice(["France"], "  ")).toBe(-1);
    });
});
