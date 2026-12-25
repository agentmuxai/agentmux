// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { codeOf, namesIn, problemsOf } from "./check-data-dir.mjs";

const file = (rel, text) => ({ rel, text });

describe("check-data-dir", () => {
    it("finds names joined as a string, a format! and a constant", () => {
        const found = namesIn([
            file("a/src/x.rs", 'const FILE_NAME: &str = "kept.json";\nfn f(data_dir: &Path) { data_dir.join(FILE_NAME); }'),
            file("a/src/y.rs", 'fn f() { get_mux_data_dir()\n    .join("folder").join("inner"); }'),
            file("a/src/z.rs", 'fn f(p: &P) { p.data_dir.join(format!("port-{}", 1)); }'),
            file("a/src/q.rs", "fn f(data_dir: &Path) { data_dir.join(crate::x::FILE_NAME); }"),
        ]);
        expect([...found.keys()].sort()).toEqual(["folder", "kept.json", "port-*"]);
        expect([...found.get("kept.json")].sort()).toEqual(["a/src/q.rs", "a/src/x.rs"]);
    });

    it("leaves out comments and inline test modules", () => {
        const text = '// data_dir.join("note")\n#[cfg(test)]\nmod tests {\n    fn t() { data_dir.join("fixture"); }\n}\nfn f() {}';
        expect(codeOf(text)).toBe("fn f() {}");
    });

    it("fails on a new name with no answer", () => {
        const found = namesIn([file("a/src/x.rs", 'fn f(data_dir: &Path) { data_dir.join("new-thing.json"); }')]);
        expect(problemsOf(found, [], "")).toEqual([expect.stringContaining('"new-thing.json" is kept under a version\'s data folder')]);
        const left = [{ name: "new-thing.json", answer: "left", why: "made again" }];
        expect(problemsOf(found, left, "")).toEqual([]);
    });

    it("fails on a name listed as kept that the keep rule does not name", () => {
        const found = new Map([["work", new Set(["a.rs"])]]);
        const entries = [{ name: "work", answer: "kept", why: "a person's" }];
        expect(problemsOf(found, entries, "", 'join("work")')).toEqual([]);
        expect(problemsOf(found, entries, "", "")[0]).toContain("does not name it");
    });

    it("fails on a name listed as carried that the carry does not name, and on an entry nothing uses", () => {
        const found = namesIn([file("a/src/x.rs", 'fn f(data_dir: &Path) { data_dir.join("kept"); }')]);
        const entries = [{ name: "kept", answer: "carried", why: "the person's" }];
        expect(problemsOf(found, entries, 'const DIRS: [&str; 1] = ["kept"];')).toEqual([]);
        expect(problemsOf(found, entries, "")).toEqual([expect.stringContaining("does not name it")]);
        const gone = [...entries, { name: "gone", answer: "left", why: "was a log" }];
        expect(problemsOf(found, gone, '"kept"')).toEqual([expect.stringContaining('nothing puts "gone"')]);
    });
});
