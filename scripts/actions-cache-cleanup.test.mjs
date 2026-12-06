// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Actions cache clean-up removes what no run will read again, and never a nightly build-and-test key.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { choose, isNightlyKey } from "./actions-cache-cleanup.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const DAY = 24 * 60 * 60 * 1000;
const NOW = Date.parse("2026-12-06T03:30:00Z");
const cache = (id, ref, key, idleDays) => ({
    id,
    ref,
    key,
    size_in_bytes: 1e9,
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

    it("removes a merge queue group's cache after one idle day", () => {
        expect(ids([cache(1, "refs/heads/gh-readonly-queue/main/pr-1-abc", "k", 0.5)])).toEqual([]);
        expect(ids([cache(1, "refs/heads/gh-readonly-queue/main/pr-1-abc", "k", 2)])).toEqual([1]);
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

describe("the workflows", () => {
    const read = (p) => readFileSync(join(ROOT, p), "utf8").replace(/\r\n/g, "\n");

    it("the clean-up runs daily, names its owner, and may delete caches", () => {
        const yml = read(".github/workflows/actions-cache-cleanup.yml");
        expect(yml.split("\n")[0]).toMatch(/^# owner: /);
        expect(yml).toMatch(/schedule:\n\s+- cron:/);
        expect(yml).toMatch(/^ {2}actions: write$/m);
        expect(yml).toMatch(/node scripts\/actions-cache-cleanup\.mjs/);
    });

    it("a pull request's agentmux-cef job saves no cache (it would be readable by that pull request alone)", () => {
        const yml = read(".github/workflows/ci-pr.yml");
        const job = yml.slice(yml.indexOf("\n  cef-crate:"), yml.indexOf("\n  docs:"));
        expect(job).toMatch(/^ {10}save-if: false$/m);
    });
});
