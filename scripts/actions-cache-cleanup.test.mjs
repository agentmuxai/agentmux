// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Actions cache clean-up removes what no run will read again, and never a nightly build-and-test key.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { BUDGET, choose, isNightlyKey } from "./actions-cache-cleanup.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const DAY = 24 * 60 * 60 * 1000;
const NOW = Date.parse("2026-12-06T03:30:00Z");
const cache = (id, ref, key, idleDays, size = 1e8, ageDays = idleDays) => ({
    id,
    ref,
    key,
    size_in_bytes: size,
    created_at: new Date(NOW - ageDays * DAY).toISOString(),
    last_accessed_at: new Date(NOW - idleDays * DAY).toISOString(),
});
const ids = (list, states = {}) => choose(list, (n) => states[n] ?? "open", NOW).map((d) => d.cache.id);

describe("choose", () => {
    it("removes the caches of a closed or merged pull request, whatever their age", () => {
        expect(ids([cache(1, "refs/pull/10/merge", "v0-rust-cef-crate-Linux-x64-a", 0)], { 10: "closed" })).toEqual([1]);
    });

    it("keeps the caches of an open pull request in use, and removes them after three idle days", () => {
        expect(ids([cache(1, "refs/pull/10/merge", "k", 2)])).toEqual([]);
        expect(ids([cache(1, "refs/pull/10/merge", "k", 4)])).toEqual([1]);
    });

    it("removes a merge queue group's cache after two idle hours", () => {
        expect(ids([cache(1, "refs/heads/gh-readonly-queue/main/pr-1-abc", "k", 1 / 24)])).toEqual([]);
        expect(ids([cache(1, "refs/heads/gh-readonly-queue/main/pr-1-abc", "k", 0.25)])).toEqual([1]);
    });

    it("leaves main's caches for eight idle days, so a weekly job keeps its cache", () => {
        expect(ids([cache(1, "refs/heads/main", "k", 7)])).toEqual([]);
        expect(ids([cache(1, "refs/heads/main", "k", 9)])).toEqual([1]);
    });

    it("never removes a nightly build-and-test key, on any ref, at any age", () => {
        const keys = ["v0-rust-test-build-and-test-Darwin-arm64-9ac39032-a3fc25c5", "v0-rust-release-build-and-test-Darwin-arm64-9ac39032-a3fc25c5"];
        expect(isNightlyKey(keys[0])).toBe(true);
        expect(isNightlyKey("v0-rust-rust-Linux-x64-3e565a64-1d4d357a")).toBe(false);
        for (const key of keys) {
            expect(ids([cache(1, "refs/heads/main", key, 30), cache(2, "refs/pull/10/merge", key, 30)], { 10: "closed" })).toEqual([]);
        }
    });
});

describe("a cache superseded by a newer one of its family", () => {
    it("is removed once it is an hour idle, and the newest stays", () => {
        const old = cache(1, "refs/heads/main", "v0-rust-rust-Linux-x64-3e565a64-aaaaaaaa", 0.5, 1e8, 2);
        const fresh = cache(2, "refs/heads/main", "v0-rust-rust-Linux-x64-3e565a64-bbbbbbbb", 0, 1e8, 0);
        expect(ids([old, fresh])).toEqual([1]);
    });

    it("is kept while it is still being read, and a family on another ref or of another job is its own", () => {
        const old = cache(1, "refs/heads/main", "v0-rust-rust-Linux-x64-3e565a64-aaaaaaaa", 0.02, 1e8, 2);
        const fresh = cache(2, "refs/heads/main", "v0-rust-rust-Linux-x64-3e565a64-bbbbbbbb", 0, 1e8, 0);
        const other = cache(3, "refs/heads/main", "v0-rust-rust-Windows_NT-x64-3e565a64-aaaaaaaa", 1, 1e8, 3);
        const pr = cache(4, "refs/pull/10/merge", "v0-rust-rust-Linux-x64-3e565a64-aaaaaaaa", 1, 1e8, 3);
        expect(ids([old, fresh, other, pr])).toEqual([]);
    });
});

describe("the budget", () => {
    it("removes the least recently used until the rest fit, and never a nightly key", () => {
        const nightly = cache(1, "refs/heads/main", "v0-rust-test-build-and-test-Darwin-arm64-9ac39032-a3fc25c5", 2, 2e9);
        const a = cache(2, "refs/heads/main", "fam-a-11111111", 0.2, 3e9);
        const b = cache(3, "refs/heads/main", "fam-b-22222222", 1, 3e9);
        const c = cache(4, "refs/heads/main", "fam-c-33333333", 0.1, 3e9);
        // 11 GB in all; the least recently used of the others (b) goes, and 8 GB is within the budget.
        expect(ids([nightly, a, b, c])).toEqual([3]);
        // At 14 GB it goes on to the next least recently used (d), then stops.
        const d = cache(5, "refs/heads/main", "fam-d-44444444", 0.3, 3e9);
        expect(ids([nightly, a, b, c, d])).toEqual([3, 5]);
        expect(BUDGET).toBe(8e9);
    });

    it("removes nothing when the caches fit", () => {
        expect(ids([cache(1, "refs/heads/main", "fam-a-11111111", 0.2, 3e9)])).toEqual([]);
    });
});

describe("the workflows", () => {
    const read = (p) => readFileSync(join(ROOT, p), "utf8").replace(/\r\n/g, "\n");

    it("the clean-up runs daily, names its owner, and may delete caches", () => {
        const yml = read(".github/workflows/actions-cache-cleanup.yml");
        expect(yml.split("\n")[0]).toMatch(/^# owner: /);
        expect(yml).toMatch(/schedule:\n\s+- cron:/);
        // GitHub drops scheduled runs: the clean-up also follows a release and the nightly, whose run is the one that needs the room.
        expect(yml).toMatch(/workflow_run:\n(?:\s+#.*\n)+\s+workflows: \[Release, 'CI — nightly cross-platform build \\\+ test', 'CI \(PR\) — compile tests \\\+ run'\]/);
        // ... and after a push to main's CI, which is where main's caches are saved; one clean-up at a time.
        expect(yml).toMatch(/github\.event\.workflow_run\.event == 'push'/);
        expect(yml).toMatch(/concurrency:\n\s+group: actions-cache-cleanup\n\s+cancel-in-progress: false/);
        expect(yml).toMatch(/^ {2}actions: write$/m);
        expect(yml).toMatch(/node scripts\/actions-cache-cleanup\.mjs/);
    });

    it("a pull request's agentmux-cef jobs save no cache (a PR cache would be readable by that pull request alone)", () => {
        const yml = read(".github/workflows/ci-pr.yml");
        const linux = yml.slice(yml.indexOf("\n  cef-crate:"), yml.indexOf("\n  cef-windows:"));
        expect(linux).toMatch(/^ {10}save-if: false$/m);
        const windows = yml.slice(yml.indexOf("\n  cef-windows:"), yml.indexOf("\n  vault-pam:"));
        expect(windows).toMatch(/^ {10}save-if: false$/m);
    });
});
