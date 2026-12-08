// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { matchesQuery, searchWords, snippetOf } from "./chat-search-model";

describe("the words of a search", () => {
    it("are the blank-separated ones that hold a letter or a digit", () => {
        expect(searchWords("  build  - failed ()  ")).toEqual(["build", "failed"]);
        expect(searchWords("   ")).toEqual([]);
    });
});

describe("a snippet", () => {
    it("marks each searched word, whatever its case", () => {
        expect(snippetOf("The Build failed on Windows", "build windows")).toEqual([
            { text: "The ", hit: false },
            { text: "Build", hit: true },
            { text: " failed on ", hit: false },
            { text: "Windows", hit: true },
        ]);
    });

    it("cuts a long message around its first match and says it was cut", () => {
        const body = `${"lorem ipsum ".repeat(30)}needle ${"dolor sit ".repeat(30)}`;
        const parts = snippetOf(body, "needle");
        expect(parts[0]).toEqual({ text: "…", hit: false });
        expect(parts.at(-1)).toEqual({ text: "…", hit: false });
        expect(parts.filter((p) => p.hit).map((p) => p.text)).toEqual(["needle"]);
        expect(parts.map((p) => p.text).join("").length).toBeLessThan(180);
    });

    it("takes a word with a regular expression character as plain text", () => {
        expect(snippetOf("cost (est.) is $5", "(est.)").filter((p) => p.hit).map((p) => p.text)).toEqual(["(est.)"]);
    });

    it("is the start of the text when nothing matches, and nothing when the text is empty", () => {
        expect(snippetOf("hello there", "zzz")).toEqual([{ text: "hello there", hit: false }]);
        expect(snippetOf("   ", "zzz")).toEqual([]);
    });
});

describe("the fake store's match", () => {
    it("wants every word, whole, with the last as a prefix", () => {
        expect(matchesQuery("The build failed on Windows", "BUILD fail")).toBe(true);
        expect(matchesQuery("build is green", "build gre")).toBe(true);
        expect(matchesQuery("build is green", "reen")).toBe(false);
        expect(matchesQuery("lunch?", "build")).toBe(false);
        expect(matchesQuery("anything", "  ")).toBe(false);
    });
});
