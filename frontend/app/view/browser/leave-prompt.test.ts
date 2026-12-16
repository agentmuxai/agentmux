// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { notePersonClose, takePersonClose } from "./leave-prompt";

describe("person closes", () => {
    it("are reported once, as the pane closes", () => {
        notePersonClose(["p1", "p2"]);
        expect(takePersonClose("p1")).toBe(true);
        expect(takePersonClose("p1")).toBe(false);
        expect(takePersonClose("p2")).toBe(true);
        expect(takePersonClose("never-noted")).toBe(false);
    });
});
