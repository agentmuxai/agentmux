// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The repository's Actions caches are limited to 10 GB. A cache a pull request run saves is keyed to that pull request's merge ref,
// which no other ref can read, yet a Rust build cache is a third of a gigabyte to a gigabyte and a half. A few days of pull requests
// filled the cap and pushed out the nightly's warm macOS cache (hours to rebuild). So in a workflow that a pull request starts,
// every Rust cache restores only: its `save-if` is false for a pull request (the run on main, a schedule or a dispatch saves).
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const WORKFLOWS = join(dirname(fileURLToPath(import.meta.url)), "..", ".github", "workflows");

/** The `on:` block of a workflow's text (up to the next top-level key). */
function onBlock(text) {
    const m = /^on:\s*\n((?:[ \t]+.*\n|\s*\n)*)/m.exec(text);
    return m ? m[1] : "";
}

/** Each use of the Rust cache, with the lines of its step up to the next step. */
export function rustCacheSteps(text) {
    const lines = text.replace(/\r\n/g, "\n").split("\n");
    const found = [];
    for (let i = 0; i < lines.length; i++) {
        if (!/uses:\s*Swatinem\/rust-cache@/.test(lines[i])) continue;
        const indent = /^(\s*)/.exec(lines[i])[1].length;
        const step = [lines[i]];
        for (let j = i + 1; j < lines.length; j++) {
            const here = /^(\s*)\S/.exec(lines[j]);
            if (here && here[1].length <= indent && /^\s*-\s/.test(lines[j])) break;
            if (here && here[1].length < indent) break;
            step.push(lines[j]);
        }
        found.push({ line: i + 1, step: step.join("\n") });
    }
    return found;
}

/** Whether the step's `save-if` is false for a pull request: absent and `true` save; `false` and an event test do not. */
export function restoresOnPullRequest(step) {
    const m = /^\s*save-if:\s*(.+?)\s*$/m.exec(step);
    if (!m) return false;
    const v = m[1];
    if (v === "false") return true;
    if (v === "true") return false;
    return /github\.event_name\s*(==\s*'(push|schedule)'|!=\s*'pull_request')/.test(v);
}

/**
 * Workflows that a pull request starts and that no run on main (a push or a schedule) ever runs: a cache restored from main
 * would not exist, so a restore-only step would build cold on every push of the pull request. They save on the pull request on
 * purpose (the clean-up removes a closed pull request's caches, and idle ones after three days). Name the reason when adding
 * one. A workflow not listed here must have a run on main that saves, or the test fails it.
 */
const SAVES_ON_PULL_REQUEST_ON_PURPOSE = new Map([
    ["windows-service-check.yml", "a pull request only: no run on main makes a cache to restore"],
    ["build-server-package.yml", "called by a release (a tag ref a pull request cannot read) or dispatched: no push or schedule on main saves it"],
    ["headless-upgrade-check.yml", "called by a release (a tag ref a pull request cannot read) or dispatched: no push or schedule on main saves it"],
]);

const files = readdirSync(WORKFLOWS).filter((f) => f.endsWith(".yml"));

describe("a pull request run restores the Rust cache and does not save it", () => {
    it("reads the workflows", () => {
        expect(files.length).toBeGreaterThan(10);
    });

    for (const f of files) {
        const text = readFileSync(join(WORKFLOWS, f), "utf8").replace(/\r\n/g, "\n");
        const startsOnPullRequest = /^\s+pull_request:/m.test(onBlock(text));
        const steps = rustCacheSteps(text);
        if (!startsOnPullRequest || steps.length === 0) continue;
        if (SAVES_ON_PULL_REQUEST_ON_PURPOSE.has(f)) {
            it(`${f}: saves on a pull request on purpose, and still needs it (${SAVES_ON_PULL_REQUEST_ON_PURPOSE.get(f)})`, () => {
                expect(/^\s+(push|schedule):/m.test(onBlock(text)), `${f} now runs on main: make its cache restore-only on a pull request and drop it from the list`).toBe(false);
            });
            continue;
        }
        it(`${f}: ${steps.length} Rust cache step(s) save only off a pull request, and a run on main saves`, () => {
            expect(/^\s+(push|schedule):/m.test(onBlock(text)), `${f} has no push or schedule run on main to save the cache a pull request restores: let the pull request save and list it above`).toBe(true);
            for (const s of steps) {
                expect(restoresOnPullRequest(s.step), `${f}:${s.line} saves on a pull request; add save-if: \${{ github.event_name != 'pull_request' }} (or == 'push')`).toBe(true);
            }
        });
    }

    it("tells a restoring step from a saving one", () => {
        expect(restoresOnPullRequest("- uses: Swatinem/rust-cache@v2\n  with:\n    key: a")).toBe(false);
        expect(restoresOnPullRequest("- uses: Swatinem/rust-cache@v2\n  with:\n    save-if: true")).toBe(false);
        expect(restoresOnPullRequest("- uses: Swatinem/rust-cache@v2\n  with:\n    save-if: false")).toBe(true);
        expect(restoresOnPullRequest("- uses: Swatinem/rust-cache@v2\n  with:\n    save-if: ${{ github.event_name == 'push' }}")).toBe(true);
        expect(restoresOnPullRequest("- uses: Swatinem/rust-cache@v2\n  with:\n    save-if: ${{ github.event_name != 'pull_request' }}")).toBe(true);
        expect(restoresOnPullRequest("- uses: Swatinem/rust-cache@v2\n  with:\n    save-if: ${{ matrix.os == 'macos-latest' }}")).toBe(false);
    });

    it("finds a step's own lines only", () => {
        const text = "steps:\n  - uses: Swatinem/rust-cache@v2\n    with:\n      save-if: false\n  - name: next\n    run: x\n";
        const [one] = rustCacheSteps(text);
        expect(one.step).toContain("save-if: false");
        expect(one.step).not.toContain("next");
    });
});
