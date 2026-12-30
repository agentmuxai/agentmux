// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { diffLineClass, diffLines, lineDiff } from "./line-diff";

describe("line-diff", () => {
    describe("lineDiff", () => {
        it("returns empty string for empty inputs", () => {
            expect(lineDiff("", "")).toBe("");
        });

        it("prefixes unchanged lines with two spaces", () => {
            expect(lineDiff("alpha\nbeta\n", "alpha\nbeta\n")).toBe("  alpha\n  beta\n");
        });

        it("marks additions and removals correctly", () => {
            const from = "line 1\nline 2\nline 3\n";
            const to = "line 1\nline 2 modified\nline 3\nline 4\n";
            expect(lineDiff(from, to)).toBe("  line 1\n- line 2\n+ line 2 modified\n  line 3\n+ line 4\n");
        });

        it("handles Windows CRLF line endings", () => {
            const from = "first\r\nsecond\r\n";
            const to = "first\r\nchanged\r\n";
            expect(lineDiff(from, to)).toBe("  first\n- second\n+ changed\n");
        });

        it("handles inputs without trailing newlines", () => {
            const from = "a\nb";
            const to = "a\nc";
            expect(lineDiff(from, to)).toBe("  a\n- b\n+ c\n");
        });

        it("handles mixed line endings across inputs", () => {
            const from = "a\r\nb";
            const to = "a\nb\n";
            expect(lineDiff(from, to)).toBe("  a\n  b\n");
        });

        it("omits diff when line counts exceed comparison cell cap", () => {
            const n = 2001;
            const from = new Array(n).fill("x").join("\n");
            const to = new Array(n).fill("y").join("\n");
            const result = lineDiff(from, to);
            expect(result).toBe(`(diff omitted: ${n} x ${n} lines exceeds the 4000000-cell comparison cap)`);
        });
    });

    describe("diffLineClass", () => {
        it("returns added class for lines starting with + ", () => {
            expect(diffLineClass("+ added line")).toBe("native-memory-diff-line is-added");
        });

        it("returns removed class for lines starting with - ", () => {
            expect(diffLineClass("- removed line")).toBe("native-memory-diff-line is-removed");
        });

        it("returns base class for unchanged lines and other prefixes", () => {
            expect(diffLineClass("  unchanged line")).toBe("native-memory-diff-line");
            expect(diffLineClass("some header text")).toBe("native-memory-diff-line");
            expect(diffLineClass("")).toBe("native-memory-diff-line");
        });
    });

    describe("diffLines", () => {
        it("splits text into lines and drops single trailing empty line", () => {
            expect(diffLines("  line 1\n+ line 2\n")).toEqual(["  line 1", "+ line 2"]);
            expect(diffLines("  line 1\n- line 2")).toEqual(["  line 1", "- line 2"]);
        });

        it("returns empty array for empty input", () => {
            expect(diffLines("")).toEqual([]);
        });

        it("preserves internal empty lines", () => {
            expect(diffLines("  line 1\n\n+ line 2\n")).toEqual(["  line 1", "", "+ line 2"]);
        });
    });
});
