// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// ci-nightly-build.yml has no macOS release leg: ci-nightly-artifacts.yml builds the same programs in the release profile
// on macOS every night. These tests fail when that stops being true, so a program can't lose its macOS release build unseen.
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (...parts) => readFileSync(join(ROOT, ...parts), "utf8").replace(/\r\n/g, "\n");

/** Programs the nightly macOS packages don't build in the release profile, and why that is enough. */
const NOT_IN_THE_PACKAGES = {
    "agentmux-tray": "a few lines over its library, which the launcher links; the `rest` test leg compiles the program",
    "agentmux-keysvc": "a Windows service; on macOS its main() only says so",
};

/** The workspace's packages that make a program. */
function programs() {
    const members = /^members = \[(.*)\]$/m.exec(read("Cargo.toml"))[1].match(/crates\/[\w-]+/g);
    return members
        .filter((dir) => /^\[\[bin\]\]$/m.test(read(dir, "Cargo.toml")) || existsSync(join(ROOT, dir, "src/main.rs")))
        .map((dir) => /^name = "([^"]+)"$/m.exec(read(dir, "Cargo.toml"))[1]);
}

/** One job of a workflow: from its two-space key to the next one. */
function job(text, id) {
    const from = text.search(new RegExp(`^ {2}${id}:$`, "m"));
    expect(from, id).toBeGreaterThan(-1);
    const next = text.slice(from + 1).search(/^ {2}[\w-]+:$/m);
    return next === -1 ? text.slice(from) : text.slice(from, from + 1 + next);
}

/** The packages a Taskfile task's `cargo build --release` names. */
function taskPackages(name) {
    const text = read("Taskfile.yml");
    const from = text.indexOf(`\n    ${name}:\n`);
    expect(from, name).toBeGreaterThan(-1);
    const next = text.slice(from + 1).search(/\n {4}[\w:-]+:\n/);
    const line = text.slice(from, from + 1 + next).split("\n").find((l) => /cargo build --release /.test(l)) ?? "";
    return [...line.matchAll(/ -p ([\w-]+)/g)].map((m) => m[1]);
}

describe("the macOS release build of every night", () => {
    it("is not in ci-nightly-build.yml, whose macOS legs are test legs", () => {
        const matrix = job(read(".github/workflows/ci-nightly-build.yml"), "build-and-test");
        expect(matrix).toMatch(/^ {8}os: \[windows-latest, ubuntu-latest\]$/m);
        expect(matrix).not.toMatch(/- os: macos-latest\n {12}mode: release/);
    });

    it("is run by ci-nightly-artifacts.yml, on a schedule, through the release's own macOS workflow", () => {
        const nightly = read(".github/workflows/ci-nightly-artifacts.yml");
        expect(nightly).toMatch(/^ {2}schedule:\n {4}- cron: /m);
        expect(job(nightly, "macos")).toMatch(/^ {4}uses: \.\/\.github\/workflows\/build-macos\.yml$/m);
    });

    it("builds each piece on macos-latest", () => {
        const workflow = read(".github/workflows/build-macos.yml");
        for (const piece of ["srv", "host", "helpers"]) {
            const text = job(workflow, piece);
            expect(text, piece).toMatch(/^ {4}runs-on: macos-latest\b/m);
            expect(text, piece).toContain(`bash scripts/package-macos.sh --only ${piece} `);
        }
    });

    it("runs, for each piece, what the next test reads", () => {
        const packaging = read("scripts/package-macos.sh");
        const piece = (id) => new RegExp(`^ {4}${id}\\)$[\\s\\S]*?;;`, "m").exec(packaging)?.[0] ?? "";
        expect(piece("srv")).toMatch(/^ +build_srv$/m);
        expect(piece("host")).toMatch(/^ +task build:host$/m);
        expect(piece("helpers")).toContain("bash scripts/build-remote-helpers.sh ");
        expect(read("scripts/release-lto.sh")).toMatch(/^build_srv\(\) \{$[\s\S]*?^ +task build:backend$/m);
    });

    it("builds every program of the workspace, but for the ones named above", () => {
        const built = new Set([...taskPackages("build:backend:rust:darwin"), ...taskPackages("build:host:darwin")]);
        const helpers = read("scripts/build-remote-helpers.sh");
        expect(helpers).toContain("aarch64-apple-darwin");
        for (const m of helpers.matchAll(/cargo zigbuild --release .*-p ([\w-]+)/g)) built.add(m[1]);
        expect(built).toContain("agentmux-srv");
        expect(built).toContain("agentmux-cef");
        expect(programs().filter((p) => !built.has(p)).sort()).toEqual(Object.keys(NOT_IN_THE_PACKAGES).sort());
    });
});
