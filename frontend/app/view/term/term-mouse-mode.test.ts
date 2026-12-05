// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { programKeepsRightClick } from "./term-mouse-mode";

describe("programKeepsRightClick", () => {
    it("leaves the right-click to the pane menu while no program asked for mouse reports", () => {
        expect(programKeepsRightClick("none", false)).toBe(false);
        expect(programKeepsRightClick(undefined, false)).toBe(false);
        expect(programKeepsRightClick(null, false)).toBe(false);
    });

    it("gives it to the program for every mouse reporting mode", () => {
        for (const mode of ["x10", "vt200", "drag", "any"]) {
            expect(programKeepsRightClick(mode, false), mode).toBe(true);
        }
    });

    it("Shift sends it to AgentMux's pane menu whatever the program asked", () => {
        for (const mode of ["none", "x10", "vt200", "drag", "any"]) {
            expect(programKeepsRightClick(mode, true), mode).toBe(false);
        }
    });
});
