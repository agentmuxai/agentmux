// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { soundsMasterValue } from "../sound-master";

describe("whether sounds are on", () => {
    it("is on in an installed build and off in a source-tree build when the person has not said", () => {
        expect(soundsMasterValue(undefined, false)).toBe(true);
        expect(soundsMasterValue(undefined, true)).toBe(false);
    });

    it("follows the person's setting in either build", () => {
        expect(soundsMasterValue(true, true)).toBe(true);
        expect(soundsMasterValue(false, true)).toBe(false);
        expect(soundsMasterValue(true, false)).toBe(true);
        expect(soundsMasterValue(false, false)).toBe(false);
    });
});
