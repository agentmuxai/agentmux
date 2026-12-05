// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { foundIn, TEST_ONLY_NAMES } from "./check-release-binary-strings.mjs";

describe("check-release-binary-strings", () => {
    it("finds a test-only name as UTF-8 text or as UTF-16 text, and nothing in a program without one", () => {
        const name = TEST_ONLY_NAMES[1];
        expect(foundIn(Buffer.concat([Buffer.from("MZ....."), Buffer.from(name), Buffer.from("....")]))).toEqual([name]);
        expect(foundIn(Buffer.concat([Buffer.from("MZ"), Buffer.from(name, "utf16le")]))).toEqual([name]);
        expect(foundIn(Buffer.from("MZ a program that reads AGENTMUX_DATA_DIR and nothing test-only"))).toEqual([]);
    });

    it("names the variables a debug build reads", () => {
        expect(TEST_ONLY_NAMES).toContain("AGENTMUX_TEST_SKIP_ABOVE_CHECK");
        expect(TEST_ONLY_NAMES).toContain("AGENTMUX_TEST_SKIP_SIGNATURE_CHECK");
        expect(TEST_ONLY_NAMES).toContain("agentmux-test-release-source");
        expect(TEST_ONLY_NAMES).toContain("AgentMux Test Only");
    });
});
