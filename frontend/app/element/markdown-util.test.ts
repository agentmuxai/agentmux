// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { transformBlocks } from "./markdown-util";

describe("markdown-util", () => {
    describe("transformBlocks", () => {
        it("returns original content unchanged when no block markers exist", () => {
            const input = "Hello world\nThis is plain markdown\nNo blocks here.";
            const { content, blocks } = transformBlocks(input);
            expect(content).toBe(input);
            expect(blocks.size).toBe(0);
        });

        it("transforms a well-formed block into an inline placeholder and stores it in the blocks map", () => {
            const input = [
                "Intro text",
                '@@@start code "block-1"',
                "const x = 1;",
                "console.log(x);",
                '@@@end code "block-1"',
                "Outro text",
            ].join("\n");

            const { content, blocks } = transformBlocks(input);

            expect(content).toBe("Intro text\n!!!code[\"block-1\"]!!!\nOutro text");
            expect(blocks.size).toBe(1);

            const block = blocks.get('code["block-1"]');
            expect(block).toBeDefined();
            expect(block?.type).toBe("code");
            expect(block?.id).toBe('"block-1"');
            expect(block?.opts).toBeNull();
            expect(block?.content).toBe("const x = 1;\nconsole.log(x);");
        });

        it("parses valid JSON options following the block ID", () => {
            const input = [
                '@@@start panel "p-1" {"title": "Summary", "collapsed": true}',
                "Panel body",
                '@@@end panel "p-1"',
            ].join("\n");

            const { content, blocks } = transformBlocks(input);
            expect(content).toBe('!!!panel["p-1"]!!!');

            const block = blocks.get('panel["p-1"]');
            expect(block?.opts).toEqual({ title: "Summary", collapsed: true });
        });

        it("ignores options that are not JSON objects (e.g. invalid JSON, arrays, primitives)", () => {
            const invalidJson = [
                '@@@start widget "w-1" {invalid json}',
                "Content",
                '@@@end widget "w-1"',
            ].join("\n");
            expect(transformBlocks(invalidJson).blocks.get('widget["w-1"]')?.opts).toBeNull();

            const arrayOpts = [
                '@@@start widget "w-2" [1, 2, 3]',
                "Content",
                '@@@end widget "w-2"',
            ].join("\n");
            expect(transformBlocks(arrayOpts).blocks.get('widget["w-2"]')?.opts).toBeNull();

            const primitiveOpts = [
                '@@@start widget "w-3" "string-opt"',
                "Content",
                '@@@end widget "w-3"',
            ].join("\n");
            expect(transformBlocks(primitiveOpts).blocks.get('widget["w-3"]')?.opts).toBeNull();
        });

        it("handles escaped quotes inside the block ID", () => {
            const input = [
                '@@@start note "id-\\"escaped\\"-test"',
                "Note content",
                '@@@end note "id-\\"escaped\\"-test"',
            ].join("\n");

            const { content, blocks } = transformBlocks(input);
            expect(content).toBe('!!!note["id-\\"escaped\\"-test"]!!!');

            const block = blocks.get('note["id-\\"escaped\\"-test"]');
            expect(block).toBeDefined();
            expect(block?.id).toBe('"id-\\"escaped\\"-test"');
        });

        it("emits and stores unclosed block at end of content", () => {
            const input = [
                "Preamble",
                '@@@start card "c-unclosed"',
                "Line 1",
                "Line 2",
            ].join("\n");

            const { content, blocks } = transformBlocks(input);
            expect(content).toBe("Preamble\n!!!card[\"c-unclosed\"]!!!");

            const block = blocks.get('card["c-unclosed"]');
            expect(block?.content).toBe("Line 1\nLine 2");
        });

        it("treats end marker with no matching open block as regular content", () => {
            const input = 'Line 1\n@@@end note "n-1"\nLine 2';
            const { content, blocks } = transformBlocks(input);
            expect(content).toBe(input);
            expect(blocks.size).toBe(0);
        });

        it("treats end marker with mismatched type or id as regular block content", () => {
            const input = [
                '@@@start note "n-1"',
                '@@@end note "n-different"',
                '@@@end other "n-1"',
                "Actual content",
                '@@@end note "n-1"',
            ].join("\n");

            const { content, blocks } = transformBlocks(input);
            expect(content).toBe('!!!note["n-1"]!!!');

            const block = blocks.get('note["n-1"]');
            expect(block?.content).toBe('@@@end note "n-different"\n@@@end other "n-1"\nActual content');
        });

        it("treats malformed start markers as regular content", () => {
            const missingId = "@@@start code\nSome code\n@@@end code";
            expect(transformBlocks(missingId).blocks.size).toBe(0);

            const unquotedId = "@@@start code unquoted_id\nSome code\n@@@end code unquoted_id";
            expect(transformBlocks(unquotedId).blocks.size).toBe(0);

            const malformedEnd = [
                '@@@start note "n-1"',
                "@@@end",
                "@@@end note",
                "@@@end note unquoted_id",
                '@@@end note "n-1"',
            ].join("\n");
            const res = transformBlocks(malformedEnd);
            expect(res.blocks.size).toBe(1);
            expect(res.blocks.get('note["n-1"]')?.content).toBe("@@@end\n@@@end note\n@@@end note unquoted_id");
        });

        it("treats a nested @@@start line inside an open block as block content", () => {
            const input = [
                '@@@start card "c-1"',
                "line 1",
                '@@@start card "c-2"',
                "line 2",
                '@@@end card "c-1"',
            ].join("\n");

            const { content, blocks } = transformBlocks(input);
            expect(content).toBe('!!!card["c-1"]!!!');
            expect(blocks.size).toBe(1);
            expect(blocks.get('card["c-1"]')?.content).toBe('line 1\n@@@start card "c-2"\nline 2');
        });

        it("handles multiple consecutive blocks", () => {
            const input = [
                '@@@start block "b-1"',
                "First",
                '@@@end block "b-1"',
                "Middle text",
                '@@@start block "b-2"',
                "Second",
                '@@@end block "b-2"',
            ].join("\n");

            const { content, blocks } = transformBlocks(input);
            expect(content).toBe('!!!block["b-1"]!!!\nMiddle text\n!!!block["b-2"]!!!');
            expect(blocks.size).toBe(2);
            expect(blocks.get('block["b-1"]')?.content).toBe("First");
            expect(blocks.get('block["b-2"]')?.content).toBe("Second");
        });
    });
});
