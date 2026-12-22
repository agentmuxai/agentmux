// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The vendored art placements: the HwN picture renders inline (so its theme
// fills follow the theme), and an outcome glyph appears for done and the
// failed outcomes only — every other outcome keeps its words and pill tone,
// with no picture pretending to say more.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";

import { ArtPicture, OutcomeGlyph } from "./ArtGlyph";

afterEach(() => cleanup());

describe("vendored art glyphs", () => {
    it("renders the drone picture inline, decorative", () => {
        const { container } = render(() => <ArtPicture />);
        const picture = container.querySelector(".art-picture");
        expect(picture?.querySelector("svg")).toBeTruthy();
        expect(picture?.getAttribute("aria-hidden")).toBe("true");
    });

    it("gives done and the failed outcomes a glyph, and the rest none", () => {
        for (const result of ["done", "failed", "missed", "error"]) {
            const { container } = render(() => <OutcomeGlyph result={result} animateKey={`t:${result}`} />);
            expect(container.querySelector(".art-glyph svg"), result).toBeTruthy();
            cleanup();
        }
        for (const result of ["running", "waiting", "needs_attention", "skipped", "cancelled", "pending", "lost"]) {
            const { container } = render(() => <OutcomeGlyph result={result} animateKey={`t:${result}`} />);
            expect(container.querySelector(".art-glyph svg"), result).toBeNull();
            cleanup();
        }
    });

    it("plays in on an outcome's first sight only, not on a refresh remount", () => {
        const key = "t:refresh-remount";
        const first = render(() => <OutcomeGlyph result="done" animateKey={key} />);
        expect(first.container.querySelector(".art-glyph--in svg")).toBeTruthy();
        cleanup();
        const remount = render(() => <OutcomeGlyph result="done" animateKey={key} />);
        expect(remount.container.querySelector(".art-glyph svg")).toBeTruthy();
        expect(remount.container.querySelector(".art-glyph--in")).toBeNull();
        cleanup();
        const changed = render(() => <OutcomeGlyph result="failed" animateKey={`${key}:failed`} />);
        expect(changed.container.querySelector(".art-glyph--in svg")).toBeTruthy();
    });
});
