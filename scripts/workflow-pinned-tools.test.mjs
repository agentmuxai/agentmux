// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A tool that goes into a release is one we chose. A download from a tag that moves (continuous, latest,
// nightly) or a `gem install` with no version takes whatever is there on the day of the build. This reads every
// workflow and CI install script and fails on either.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(ROOT, path), "utf8").replace(/\r\n/g, "\n");

const FILES = [
    ...readdirSync(join(ROOT, ".github/workflows"))
        .filter((name) => /\.ya?ml$/.test(name))
        .map((name) => `.github/workflows/${name}`),
    ...readdirSync(join(ROOT, "scripts"))
        .filter((name) => /^ci-.*\.sh$/.test(name) && !name.endsWith(".test.sh"))
        .map((name) => `scripts/${name}`),
];

/** The lines a shell or the runner acts on: comments are left out. */
const codeLines = (path) =>
    read(path)
        .split("\n")
        .map((text, i) => ({ text, at: `${path}:${i + 1}` }))
        .filter(({ text }) => !/^\s*#/.test(text));

const MOVING = /releases\/(latest\/download|download\/(continuous|latest|nightly)\/)/;

describe("build tools are fixed versions", () => {
    it("downloads no release asset from a tag that moves", () => {
        const found = FILES.flatMap(codeLines).filter(({ text }) => MOVING.test(text));
        expect(found.map(({ at }) => at)).toEqual([]);
    });

    it("installs no gem without a version", () => {
        const found = FILES.flatMap(codeLines)
            .filter(({ text }) => /\bgem install\b/.test(text))
            .filter(({ text }) => !/\s(-v|--version)[ =]/.test(text));
        expect(found.map(({ at }) => at)).toEqual([]);
    });

    it("pins each Linux packaging tool to a version, and each download to a hash", () => {
        const lines = read("scripts/linux-packagers.pins")
            .split("\n")
            .filter((line) => line && !line.startsWith("#"));
        for (const tool of ["appimagetool", "runtime", "fpm"]) {
            expect(lines.filter((line) => line.startsWith(`${tool} `))).toEqual([
                expect.stringMatching(new RegExp(`^${tool} [0-9][0-9.]*$`)),
            ]);
        }
        for (const file of ["appimagetool-x86_64.AppImage", "runtime-x86_64"]) {
            expect(lines.filter((line) => line.endsWith(`  ${file}`))).toEqual([
                expect.stringMatching(/^[0-9a-f]{64} {2}/),
            ]);
        }
    });

    it("the Linux release build installs them from those pins", () => {
        const source = read(".github/workflows/build-linux.yml");
        expect(source).toContain("bash .ci-helper/scripts/ci-install-linux-packagers.sh");
        // Every checkout of the CI helpers (first try and both retries) brings the script and its pins.
        const lists = source.split("sparse-checkout: |").slice(1);
        expect(lists).toHaveLength(3);
        for (const list of lists) {
            expect(list).toContain("scripts/ci-install-linux-packagers.sh");
            expect(list).toContain("scripts/linux-packagers.pins");
        }
    });
});
