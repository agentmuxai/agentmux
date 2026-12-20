// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Unit tests for the Move in test kit fixture generator. The Rust conformance test runs the real Move in
// parsers over the generated tree; these tests cover the generator's own contract, determinism, traps,
// ground-truth shape and refusal to overwrite a non-empty directory.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { generateFixture, DEFAULT_SEED } from "./generate.mjs";
import { addOvercapFile, buildFixtureDefinition, PERSONAS } from "./lib/fixture.mjs";
import { buildGroundTruth, computeChecksums } from "./lib/ground-truth.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const tempDirs = [];
function tempDir() {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "move-in-testkit-test-"));
    tempDirs.push(dir);
    return dir;
}
afterEach(() => {
    while (tempDirs.length) fs.rmSync(tempDirs.pop(), { recursive: true, force: true });
});

const SMALL_PLATFORM = "linux";
const SMALL_PERSONA = "riley";

describe("move-in-testkit generator", () => {
    it("generates a deterministic synthetic messy laptop with ground truth and checksums", () => {
        const rootA = tempDir();
        const rootB = tempDir();
        const targetHome = "/tmp/move-in-testkit-deterministic/home";
        const targetAppdata = "/tmp/move-in-testkit-deterministic/appdata";
        const a = generateFixture({
            platform: SMALL_PLATFORM,
            persona: SMALL_PERSONA,
            seed: 4242,
            home: targetHome,
            appdata: targetAppdata,
            out: path.join(rootA, "fixture"),
            selfCheck: true,
        });
        const b = generateFixture({
            platform: SMALL_PLATFORM,
            persona: SMALL_PERSONA,
            seed: 4242,
            home: targetHome,
            appdata: targetAppdata,
            out: path.join(rootB, "fixture"),
            selfCheck: true,
        });
        const gtA = a.groundTruth;
        const gtB = b.groundTruth;
        expect(gtA.fixtureId).toBe(`riley-linux-4242`);
        expect(a.summary).toContain("planted=10");
        expect(gtA.sessions).toHaveLength(gtB.sessions.length);
        // Same definitions, same logical ground truth (SQLite bytes and checksums may differ).
        const logical = (gt) => ({
            sessions: gt.sessions.map(({ bytes, contentHash, ...rest }) => rest),
            domains: gt.domains,
            threads: gt.threads,
            planted: gt.plantedValues,
            corrections: gt.corrections,
        });
        expect(logical(gtA)).toEqual(logical(gtB));
        // Every generated file exists under out and matches its checksum entry.
        for (const file of gtA.files) {
            const generated = path.join(rootA, "fixture", file.root, ...file.relPath.split("/"));
            const data = fs.readFileSync(generated);
            expect(data.length).toBe(file.bytes);
        }
        const checksums = JSON.parse(fs.readFileSync(path.join(rootA, "fixture", "checksums.json"), "utf8"));
        expect(checksums.fixtureId).toBe(gtA.fixtureId);
        expect(checksums.files).toHaveLength(gtA.files.length);
    });

    it("covers all stores, traps, planted-value shapes, canaries, corrections and threads", () => {
        const root = tempDir();
        const { groundTruth: gt } = generateFixture({
            platform: SMALL_PLATFORM,
            persona: SMALL_PERSONA,
            seed: DEFAULT_SEED,
            home: path.join(root, "home"),
            appdata: path.join(root, "appdata"),
            out: path.join(root, "fixture"),
            selfCheck: true,
        });
        expect(new Set(gt.sessions.map((s) => s.tool))).toEqual(
            new Set(["claude_code", "codex", "gemini", "copilot", "opencode", "cursor", "windsurf", "aider", "antigravity", "exports"])
        );
        expect(new Set(gt.sessions.map((s) => s.state))).toEqual(new Set(["parsed", "skipped", "failed"]));
        expect(gt.duplicateGroups.filter((d) => d.kind === "cursor-two-store")).toHaveLength(1);
        expect(gt.duplicateGroups.filter((d) => d.kind === "content").length).toBeGreaterThanOrEqual(5);
        expect(new Set(gt.problems.map((p) => p.category))).toEqual(
            new Set(["partial-line", "no-messages", "unreadable-chat", "missing-events", "unknown-format-version", "binary"])
        );
        const shapes = new Set(gt.plantedValues.map((v) => v.shape));
        expect(shapes).toEqual(new Set(["token", "jwt", "key-value", "header", "private-key", "url-userinfo", "aws-secret"]));
        expect(new Set(gt.plantedValues.map((v) => v.kind))).toEqual(new Set(["api-key", "login", "note"]));
        for (const value of gt.plantedValues) {
            expect(value.occurrences.some((o) => o.imported)).toBe(true);
            expect(value.withheldLocations.length).toBeGreaterThan(0);
            const p = value.withheldLocations[0].path;
            expect(gt.files.some((f) => f.targetPath === p || f.targetPath.startsWith(p + path.sep))).toBe(true);
        }
        expect(gt.private.folder).toBe("books");
        expect(gt.private.canaries[0].occurrences.some((o) => o.imported)).toBe(true);
        expect(gt.corrections.repeated.occurrences.length).toBeGreaterThanOrEqual(2);
        expect(new Set(gt.corrections.repeated.occurrences.map((o) => o.sessionId)).size).toBe(2);
        expect(gt.corrections.oneOff.occurrences).toHaveLength(1);
        expect(new Set(gt.threads.map((t) => t.thread.kind))).toEqual(new Set(["todo", "failing_test", "next", "question"]));
        // Pathless stores land in General, and the private folder is its own domain with an expected edit.
        expect(gt.domains.some((d) => d.key === "general" && d.name === "General")).toBe(true);
        expect(gt.expected.domainEdits.some((e) => e.op === "private" && e.folder === "books")).toBe(true);
        // Path-shape and line-ending traps: the variant session keeps the same normalised domain and
        // its JSONL file is CRLF-terminated.
        const site2 = gt.sessions.find((s) => s.sessionId === "claude-site-2");
        expect(site2.cwd.endsWith("/")).toBe(true);
        const site2File = gt.files.find((f) => f.targetPath === site2.path);
        const site2Text = fs.readFileSync(path.join(root, "fixture", site2File.root, ...site2File.relPath.split("/")), "utf8");
        expect(site2Text).toContain("\r\n");
        const siteDomain = gt.domains.find((d) => d.sessions.some((s) => s.sessionId === "claude-site-2"));
        expect(siteDomain.sessions.some((s) => s.sessionId === "claude-site-1")).toBe(true);
        // One large valid session, total fixture well under 100 MB.
        const large = gt.sessions.find((s) => s.sessionId === "codex-large");
        expect(large.messages).toBeGreaterThan(500);
        expect(large.bytes).toBeGreaterThan(15 * 1024 * 1024);
        expect(large.bytes).toBeLessThan(25 * 1024 * 1024);
        const total = gt.files.reduce((sum, f) => sum + f.bytes, 0);
        expect(total).toBeLessThan(100 * 1024 * 1024);
        expect(gt.files.some((f) => f.relPath.endsWith("not-an-export.zip"))).toBe(true);
        expect(gt.sessions.some((s) => s.tool === "windsurf" && s.state === "failed")).toBe(true);
        // Exports folder and repositories folder are part of the persona's offered extra folders.
        expect(gt.extraFolders).toHaveLength(2);
    });

    it("constructs planted values at run time and keeps no key-shaped literal in the kit source", () => {
        const root = tempDir();
        const { groundTruth: gt } = generateFixture({
            platform: SMALL_PLATFORM,
            persona: SMALL_PERSONA,
            seed: 99,
            home: path.join(root, "home"),
            appdata: path.join(root, "appdata"),
            out: path.join(root, "fixture"),
        });
        const sourceFiles = [];
        const walk = (dir) => {
            for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
                const full = path.join(dir, entry.name);
                if (entry.isDirectory()) walk(full);
                else if (/\.(mjs|js|json|md)$/.test(entry.name)) sourceFiles.push(full);
            }
        };
        walk(HERE);
        const source = sourceFiles.map((f) => fs.readFileSync(f, "utf8")).join("\n");
        for (const value of gt.plantedValues) {
            expect(source.includes(value.value)).toBe(false);
        }
        // No long credential-prefixed word (as assembled at run time) appears as a literal in the source.
        const literal = /(?:sk-|ghp_|gho_|github_pat_|xox[baprs]-|AKIA)[A-Za-z0-9_-]{16,}/;
        expect(source).not.toMatch(literal);
    });

    it("covers both personas and all platforms' logical paths, including the alternate Windsurf location", () => {
        for (const platform of ["windows", "macos", "linux"]) {
            for (const persona of ["riley", "alex"]) {
                const ctx = buildFixtureDefinition({
                    platform,
                    persona,
                    seed: DEFAULT_SEED,
                    home: platform === "windows" ? "C:\\Users\\test" : "/tmp/test-home",
                    appdata: platform === "windows" ? "C:\\Users\\test\\AppData\\Roaming" : "/tmp/test-appdata",
                });
                const windsurf = ctx.rows.find((r) => r.tool === "windsurf");
                expect(windsurf.state).toBe("failed");
                if (platform === "windows") expect(windsurf.sourcePath.endsWith(".pb")).toBe(true);
                if (persona === "alex") expect(windsurf.sourcePath.includes("Codeium")).toBe(true);
                expect(PERSONAS[persona].working).toHaveLength(3);
                // Domain map and ground truth build cleanly for every platform/persona combination.
                const gt = buildGroundTruth(ctx);
                expect(gt.domains.length).toBeLessThanOrEqual(7);
                expect(ctx.platform).toBe(platform);
            }
        }
    });

    it("generates the corrupt-SQLite scan-only fixture", () => {
        const root = tempDir();
        const { groundTruth: gt } = generateFixture({
            platform: "linux",
            persona: SMALL_PERSONA,
            seed: 7,
            home: path.join(root, "home"),
            appdata: path.join(root, "appdata"),
            out: path.join(root, "fixture"),
            scanOnly: true,
        });
        expect(gt.scanOnly).toBe(true);
        expect(gt.sessions).toHaveLength(1);
        expect(gt.sessions[0]).toMatchObject({ tool: "cursor", state: "failed", reasonCategory: "corrupt-database" });
        expect(gt.problems).toEqual([expect.objectContaining({ tool: "cursor", category: "corrupt-database" })]);
        expect(fs.readFileSync(path.join(root, "fixture", "appdata", "Cursor", "User", "globalStorage", "state.vscdb"), "utf8")).toContain("not a sqlite database");
    });

    it("refuses a non-empty output directory and invalid arguments without writing", () => {
        const root = tempDir();
        const out = path.join(root, "fixture");
        fs.mkdirSync(out, { recursive: true });
        fs.writeFileSync(path.join(out, "keep.txt"), "existing");
        expect(() =>
            generateFixture({
                platform: SMALL_PLATFORM,
                persona: SMALL_PERSONA,
                seed: 1,
                home: path.join(root, "home"),
                appdata: path.join(root, "appdata"),
                out,
            })
        ).toThrow(/not empty/);
        expect(fs.readdirSync(out)).toEqual(["keep.txt"]);
        expect(() =>
            generateFixture({
                platform: "plan9",
                persona: SMALL_PERSONA,
                home: "a",
                appdata: "b",
                out: path.join(root, "other"),
            })
        ).toThrow(/unknown platform/);
    });

    it("overcap mode adds a listed failed sparse source without reading it", () => {
        const root = tempDir();
        const ctx = buildFixtureDefinition({
            platform: SMALL_PLATFORM,
            persona: SMALL_PERSONA,
            seed: 3,
            home: "/tmp/profile/home",
            appdata: "/tmp/profile/appdata",
        });
        // Exercise the overcap helper: a sparse file over the 2 GiB cap, listed as a failed row and problem.
        const before = ctx.rows.length;
        const beforeProblems = ctx.problems.length;
        addOvercapFile(ctx);
        expect(ctx.rows).toHaveLength(before + 1);
        expect(ctx.problems).toHaveLength(beforeProblems + 1);
        const row = ctx.rows[ctx.rows.length - 1];
        expect(row.state).toBe("failed");
        expect(row.reasonCategory).toBe("over-cap");
        expect(ctx.problems[ctx.problems.length - 1].category).toBe("over-cap");
        const file = [...ctx.files.values()].find((f) => f.relPath.endsWith("overcap-session.jsonl"));
        expect(file.sparseSize).toBe(2 * 1024 * 1024 * 1024 + 4096);
        expect(computeChecksums(ctx).length).toBe(ctx.files.size);
    });
});
