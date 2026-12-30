// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// On a pull request a newer push replaces the running CodeQL scan. On main, cancelling a running scan left a cancelled,
// red check on the commit, and a group per commit instead let a burst of merges run one 23-minute Rust scan each, side
// by side, on the runners the merge queue needs (2026-12-25). So pushes to main share one group that never cancels a
// running scan: the waiting run is the one replaced, and it starts no job, so it leaves no check behind.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/codeql.yml"), "utf8").replace(/\r\n/g, "\n");
const group = /^ {2}group: (.+)$/m.exec(source.slice(source.indexOf("\nconcurrency:")))?.[1] ?? "";

/** Evaluates the group expression for an event: only the one shape the workflow uses, `a == 'x' && b || c`. */
function groupFor(event, ref, sha) {
    const m = /^codeql-\$\{\{ github\.event_name == 'push' && 'main-push' \|\| github\.ref \}\}$/.exec(group);
    if (!m) throw new Error(`unexpected group expression: ${group}`);
    return `codeql-${event === "push" ? "main-push" : ref}`;
}

describe("the CodeQL concurrency group", () => {
    it("cancels a running scan for everything but a push, so a merge never cancels the scan of the one before", () => {
        expect(source).toMatch(
            /\nconcurrency:\n[^\n]*\n {2}cancel-in-progress: \$\{\{ github\.event_name != 'push' \}\}\n/
        );
    });

    it("puts every push to main in one group, so a burst of merges never runs two scans side by side", () => {
        const a = groupFor("push", "refs/heads/main", "aaa");
        const b = groupFor("push", "refs/heads/main", "bbb");
        expect(a).toBe(b);
        expect(a).not.toBe(groupFor("schedule", "refs/heads/main", "aaa"));
    });

    it("keeps one group per pull request ref, so a newer push to it replaces the running scan", () => {
        const first = groupFor("pull_request", "refs/pull/9/merge", "aaa");
        const second = groupFor("pull_request", "refs/pull/9/merge", "bbb");
        expect(first).toBe(second);
        expect(first).not.toBe(groupFor("pull_request", "refs/pull/10/merge", "aaa"));
    });
});
