// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Runtime menu says a plain sentence, with no internal id, when no agent is running to ask. */

import { describe, expect, it } from "vitest";
import { readFailureNote } from "./runtime-dropup-routes";

describe("the Runtime menu's note for routes it couldn't read", () => {
    it("says the agent isn't running, without the block id", () => {
        const note = readFailureNote("no agent runs in block 3f2b9c1e-8a44-4f0e-9a51-0d6c2b7e1a90");
        expect(note).toBe("Other models: shown once the agent is running.");
    });

    it("still gives any other reason", () => {
        expect(readFailureNote("the file is locked")).toBe("Other models: couldn't be read: the file is locked");
    });
});
