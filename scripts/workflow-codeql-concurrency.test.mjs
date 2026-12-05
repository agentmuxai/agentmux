// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The CodeQL workflow cancels a running scan when a newer one starts in its group. On a pull request that is right
// (the newer push replaces it); on main it left every merged commit but the last with a cancelled, red check. A push
// to main must therefore have a group of its own per commit, and a pull request must still share one per ref.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/codeql.yml"), "utf8").replace(/\r\n/g, "\n");
const group = /^ {2}group: (.+)$/m.exec(source.slice(source.indexOf("\nconcurrency:")))?.[1] ?? "";

/** Evaluates the group expression for an event: only the one shape the workflow uses, `a == 'x' && b || c`. */
function groupFor(event, ref, sha) {
    const m = /^codeql-\$\{\{ github\.event_name == 'push' && github\.sha \|\| github\.ref \}\}$/.exec(group);
    if (!m) throw new Error(`unexpected group expression: ${group}`);
    return `codeql-${event === "push" ? sha : ref}`;
}

describe("the CodeQL concurrency group", () => {
    it("still cancels a replaced scan", () => {
        expect(source).toMatch(/\nconcurrency:\n[^\n]*\n {2}cancel-in-progress: true\n/);
    });

    it("gives each push to main its own group, so one merge never cancels the scan of the one before", () => {
        const a = groupFor("push", "refs/heads/main", "aaa");
        const b = groupFor("push", "refs/heads/main", "bbb");
        expect(a).not.toBe(b);
    });

    it("keeps one group per pull request ref, so a newer push to it replaces the running scan", () => {
        const first = groupFor("pull_request", "refs/pull/9/merge", "aaa");
        const second = groupFor("pull_request", "refs/pull/9/merge", "bbb");
        expect(first).toBe(second);
        expect(first).not.toBe(groupFor("pull_request", "refs/pull/10/merge", "aaa"));
    });
});
