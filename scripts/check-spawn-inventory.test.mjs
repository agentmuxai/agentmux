// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// scripts/check-spawn-inventory.mjs, on a small tree of its own and on this repository.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { check, LIST, lineStarts, programOf } from "./check-spawn-inventory.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const made = [];
afterEach(() => made.splice(0).forEach((dir) => rmSync(dir, { recursive: true, force: true })));

function tree(files, rows) {
    const root = mkdtempSync(join(tmpdir(), "spawns-"));
    made.push(root);
    const all = { ...files, [LIST]: `[\n${rows.map((r) => `    [${r.map((v) => JSON.stringify(v)).join(", ")}]`).join(",\n")}\n]\n` };
    for (const [name, text] of Object.entries(all)) {
        mkdirSync(dirname(join(root, name)), { recursive: true });
        writeFileSync(join(root, name), text);
    }
    return root;
}

const LAUNCHER = "crates/launcher/src/a.rs";
const SRV = "crates/srv/src/b.rs";
const sources = {
    [LAUNCHER]: 'fn a() {\n    // Command::new("in a comment")\n    Command::new("git");\n    AgentCommand::new("not one");\n}\n',
    [SRV]: "fn b() {\n    tokio::process::Command::new(&exe);\n}\n",
};
const rows = [
    [LAUNCHER, '"git"', 1, "no-window: hidden", null],
    [SRV, "&exe", 1, "no-window: hidden", "own-exe: our own program"],
];

describe("check-spawn-inventory", () => {
    it("finds starts as the Rust tests do", () => {
        expect(lineStarts('    Command::new("x")')).toBe(true);
        expect(lineStarts("let c = CommandBuilder::new(shell);")).toBe(true);
        expect(lineStarts('    // Command::new("x")')).toBe(false);
        expect(lineStarts('AgentCommand::new("x")')).toBe(false);
        expect(programOf('Command::new(dir.join("bin").join(name))')).toBe('dir.join("bin"');
    });

    it("passes a list that matches the source", () => {
        expect(check(tree(sources, rows))).toEqual([]);
    });

    it("names the file, the line and the row to add for a start the list does not have", () => {
        const [problem, ...rest] = check(tree(sources, [rows[0]]));
        expect(rest).toEqual([]);
        expect(problem).toContain(`${SRV}:2: starts a program`);
        expect(problem).toContain(`["${SRV}", "&exe", 1, "<window classification>", "<environment classification>"],`);
    });

    it("asks for no environment classification outside the server's crates", () => {
        const [problem] = check(tree(sources, [rows[1]]));
        expect(problem).toContain(`${LAUNCHER}:3: `);
        expect(problem).toContain('"<window classification>", null],');
    });

    it("counts a second start beside a listed one, and names the row", () => {
        const twice = { ...sources, [LAUNCHER]: `${sources[LAUNCHER]}fn c() { Command::new("git"); }\n` };
        const [problem] = check(tree(twice, rows));
        expect(problem).toContain(`${LAUNCHER}:3,6: 2 starts of "git"`);
        expect(problem).toContain(`${LIST}:2 says 1`);
    });

    it("names a row whose start is gone", () => {
        const [problem] = check(tree({ [SRV]: sources[SRV] }, rows));
        expect(problem).toContain(`${LIST}:2: ${LAUNCHER} no longer starts "git"`);
    });

    it("refuses a server row without an environment classification, and a second row for one start", () => {
        const bare = check(tree(sources, [rows[0], [SRV, "&exe", 1, "no-window: hidden", null]]));
        expect(bare.join("\n")).toContain("needs a window classification, and an environment one");
        const double = check(tree(sources, [...rows, rows[0]]));
        expect(double.join("\n")).toContain("a second row for");
    });

    it("holds for this repository", () => {
        expect(check(ROOT)).toEqual([]);
    });

    it("is a step of CI's quick checks, in the job no change skips", () => {
        const ci = readFileSync(join(ROOT, ".github/workflows/ci-pr.yml"), "utf8").replace(/\r\n/g, "\n");
        const job = ci.split(/\n(?= {2}[a-z][a-z0-9-]*:\n)/).find((block) => block.includes("run: node scripts/check-spawn-inventory.mjs"));
        expect(job).toContain("name: doc status + grep gates");
        expect(job).not.toMatch(/\n {4}(if|needs):/);
    });
});
