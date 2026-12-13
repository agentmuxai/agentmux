// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a person reads says "instruction sets", never "bundles" (docs/specs/SPEC_BUNDLES_BECOME_INSTRUCTION_SETS_IN_ADVANCED_2026_12_12.md §4).
 * The names code, the API and the files keep (`bundle_ids`, the `bundles` action, `# [Bundle]` startup sections, "bundled" for
 * shipped-inside) are identifiers, not dictionary text, so no entry needs an exception.
 */

import { describe, expect, it } from "vitest";
import english from "./locales/en.json";

const entries = Object.entries(english as Record<string, string>);

describe("the English dictionary", () => {
    it("never shows a person the word bundle (as a whole word)", () => {
        const hits = entries.filter(([, text]) => /\bbundles?\b/i.test(text)).map(([key]) => key);
        expect(hits).toEqual([]);
    });

    it("never spells out Agent Bundle Format: the file is an AgentMux file (.abf)", () => {
        expect(entries.filter(([, text]) => /Agent Bundle Format/i.test(text)).map(([key]) => key)).toEqual([]);
        expect((english as Record<string, string>)["bundleImport.select.pick"]).toContain("AgentMux file");
    });

    it("has no Bundles section of Memory and no group on the new-agent form", () => {
        const keys = Object.keys(english);
        expect(keys).not.toContain("agentCreate.bundles.label");
        expect(keys).not.toContain("sections.memory.bundlesTip");
    });

    it("names the new home wherever it points: Settings → Agents → Advanced → Instruction sets", () => {
        const pointers = entries.filter(([, text]) => text.includes("Advanced → Instruction sets"));
        expect(pointers.length).toBeGreaterThan(0);
        expect(entries.filter(([, text]) => /Memory\s*(→|>)\s*Bundles/i.test(text))).toEqual([]);
    });
});
