// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The text a tool result adds to the search index is what its panel draws, in whatever shape the provider gave it,
 * with image/base64 payloads left out and a hard character limit.
 */

import { describe, expect, it } from "vitest";
import { toolResultText } from "./tool-result-text";

describe("toolResultText", () => {
    it("reads the terminal shapes: a raw string, stdout and stderr, output, and content", () => {
        expect(toolResultText("plain result", 1000)).toBe("plain result");
        expect(toolResultText({ stdout: "out", stderr: "err", exitCode: 1 }, 1000)).toBe("out\nerr");
        expect(toolResultText([{ count: 4821, ok: true }], 1000)).toBe("4821\ntrue");
        expect(toolResultText({ count: 4821, ok: true, note: null }, 1000)).toBe("4821\ntrue");
        expect(toolResultText([{ line: "unique diagnostic message" }], 1000)).toBe("unique diagnostic message");
        expect(toolResultText({ output: "from output" }, 1000)).toBe("from output");
        expect(toolResultText({ content: "from content" }, 1000)).toBe("from content");
    });

    it("reads nested content blocks, result lists, and text fields", () => {
        expect(
            toolResultText({ content: [{ type: "text", text: "first" }, { type: "text", text: "second" }] }, 1000)
        ).toBe("first\nsecond");
        expect(toolResultText({ files: ["a.ts", "b.ts"] }, 1000)).toBe("a.ts\nb.ts");
        expect(
            toolResultText({ matches: [{ file: "a.ts", line: 3, content: "needle here" }] }, 1000)
        ).toBe("a.ts\nneedle here");
        expect(toolResultText({ summary: "answer", links: [{ title: "T", url: "https://x.test" }] }, 1000)).toBe(
            "answer\nT\nhttps://x.test"
        );
    });

    it("leaves out image data, base64 files, whole old files and metadata scalars, keeping the drawn values", () => {
        const result = {
            content: "caption",
            images: [{ mediaType: "image/png", data: "A".repeat(10_000) }],
            file: { kind: "image", width: 100, height: 50, base64: "B".repeat(10_000) },
            originalFile: "C".repeat(10_000),
            structuredPatch: [{ lines: ["+never drawn"] }],
            exitCode: 0,
            interrupted: false,
        };
        expect(toolResultText(result, 10_000)).toBe("caption\nimage\n100\n50");
    });

    it("fills up to the character limit and stops", () => {
        expect(toolResultText({ stdout: "a".repeat(50), stderr: "b".repeat(50) }, 20)).toBe("a".repeat(20));
        expect(toolResultText({ stdout: "short", stderr: "b".repeat(100) }, 8)).toBe("short\nbb");
        expect(toolResultText({ stdout: "needle" }, 0)).toBe("");
        expect(toolResultText(null, 100)).toBe("");
    });

    it("decodes terminal output as the panel draws it: ANSI colours, CR overwrites, backspace, tabs", () => {
        const red = "\x1b[31m";
        const reset = "\x1b[0m";
        expect(toolResultText({ stdout: `hello ${red}world${reset}`, stderr: "", exitCode: 0 }, 1000)).toBe("hello world");
        expect(toolResultText({ content: `hello ${red}world${reset}` }, 1000)).toBe("hello world");
        expect(toolResultText(`hello ${red}world${reset}`, 1000)).toBe("hello world");
        expect(toolResultText({ stdout: "10%\r55%\r100%\ndone", stderr: "" }, 1000)).toBe("100%\ndone");
        expect(toolResultText({ stdout: "abc\bd", stderr: "" }, 1000)).toBe("abd");
        expect(toolResultText({ stdout: "a\tb", stderr: "" }, 1000)).toBe("a       b");
    });

    it("keeps escape codes out of the bound, and leaves raw text alone when the panel does", () => {
        const red = "\x1b[31m";
        const reset = "\x1b[0m";
        const colored = "ab".repeat(50).replace(/./g, (ch) => `${red}${ch}${reset}`);
        const text = toolResultText({ stdout: colored }, 20);
        expect(text).toBe("ab".repeat(10));
        expect(text.length).toBeLessThanOrEqual(20);
        expect(toolResultText({ content: `hello ${red}world${reset}` }, 1000, false)).toBe(
            `hello ${red}world${reset}`
        );
    });

    it("bounds an absolute-column escape to the remaining budget before it expands", () => {
        const text = toolResultText({ stdout: `x\x1b[1000000Gy`, stderr: "" }, 100);
        expect(text).toBe(`x${" ".repeat(98)}y`);
        expect(text.length).toBeLessThanOrEqual(100);
    });
});
