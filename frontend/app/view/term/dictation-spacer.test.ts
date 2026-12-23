// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { createDictationSpacer } from "./dictation-spacer";

describe("dictation into a terminal", () => {
    it("puts a space between two pieces, and none before the first or after the last", () => {
        const spacer = createDictationSpacer();
        expect(spacer.piece("git status")).toBe("git status");
        expect(spacer.piece("and then")).toBe(" and then");
    });

    it("adds none to a piece that brings its own", () => {
        const spacer = createDictationSpacer();
        spacer.piece("git");
        expect(spacer.piece(" status")).toBe(" status");
    });

    it("starts again after the person types, so a new command gets no leading space", () => {
        const spacer = createDictationSpacer();
        spacer.piece("git status");
        spacer.typed();
        expect(spacer.piece("ls")).toBe("ls");
    });
});
