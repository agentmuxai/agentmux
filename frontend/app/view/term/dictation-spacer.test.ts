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
        spacer.typed("x");
        expect(spacer.piece("ls")).toBe("ls");
    });

    it("keeps the space across what the terminal answers on its own", () => {
        const replies = [
            "\x1b[I",
            "\x1b[O",
            "\x1b[12;40R",
            "\x1b[?12;40R",
            "\x1b[?1;2c",
            "\x1b[>0;276;0c",
            "\x1b[0n",
            "\x1b[?2004;1$y",
            "\x1b[8;24;80t",
            "\x1b]11;rgb:0000/0000/0000\x1b\\",
            "\x1b]10;rgb:ffff/ffff/ffff\x07",
            "\x1bP1$r0m\x1b\\",
            "\x1b[<0;10;5M",
            "\x1b[<0;10;5m",
        ];
        for (const reply of replies) {
            const d = createDictationSpacer();
            d.piece("git status");
            d.typed(reply);
            expect(d.piece("and then"), JSON.stringify(reply)).toBe(" and then");
        }
    });

    it("starts afresh after a key, an arrow or a paste", () => {
        for (const input of ["a", "\r", "\x1b[A", "\x1b[1;5C", "\x1bOR", "\x1b]", "\x1b[200~pasted\x1b[201~", "\x1b\n"]) {
            const d = createDictationSpacer();
            d.piece("git status");
            d.typed(input);
            expect(d.piece("and then"), JSON.stringify(input)).toBe("and then");
        }
    });
});
