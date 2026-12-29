// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { existsSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { problems, proofFiles, proofsIn } from "./check-kani-run.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

const run = ({ cover = "2 of 2", verified = 2, failures = 0 } = {}) =>
    [
        "Checking harness a::proofs::first...",
        ` ** ${cover} cover properties satisfied`,
        "VERIFICATION:- SUCCESSFUL",
        "Checking harness a::proofs::second...",
        "VERIFICATION:- SUCCESSFUL",
        `Complete - ${verified} successfully verified harnesses, ${failures} failures, ${verified + failures} total.`,
    ].join("\n");

describe("a finished Kani run", () => {
    it("is fine when every proof was checked and reached its cases", () => {
        expect(problems(run(), 2)).toEqual([]);
    });
    it("is refused when a proof in the source was not checked", () => {
        expect(problems(run(), 3)).toEqual(["3 proofs are in the source, 2 were checked"]);
    });
    it("is refused when a proof could not reach a case it says it covers", () => {
        expect(problems(run({ cover: "1 of 2" }), 2)).toEqual(["a::proofs::first reached 1 of the 2 cases it says it covers"]);
    });
    it("is refused when a proof failed, or the run has no summary", () => {
        expect(problems(run({ verified: 1, failures: 1 }), 2)).toEqual(["1 of 2 proofs failed"]);
        expect(problems("Compiling agentmux-srv-core", 2)).toEqual(["the log has no summary of a finished run"]);
    });
    it("counts a proof, not a mention of one", () => {
        expect(proofsIn("#[kani::proof]\nfn a() {}\n    #[kani::proof]\n    fn b() {}\n// #[kani::proof] in a comment\n")).toBe(2);
    });
});

describe("the files that start the Kani workflow", () => {
    const workflow = readFileSync(join(ROOT, ".github/workflows/kani-proofs.yml"), "utf8");
    const listed = [...workflow.matchAll(/^ {6}- "([^"]+)"\r?$/gm)].map((m) => m[1]);
    const proofs = proofFiles(join(ROOT, "crates")).map((f) => relative(ROOT, f.file).replaceAll("\\", "/"));

    it("include every file with a proof, and the file it is named after", () => {
        expect(proofs.length).toBeGreaterThan(0);
        const subjects = proofs.map((f) => f.replace(/_proofs\.rs$/, ".rs")).filter((f) => existsSync(join(ROOT, f)));
        expect([...proofs, ...subjects].filter((f) => !listed.includes(f))).toEqual([]);
    });
    it("all exist, so a renamed file does not drop out of the list", () => {
        expect(listed.filter((f) => !existsSync(join(ROOT, f)))).toEqual([]);
    });
    it("have no proof outside the crate the workflow checks", () => {
        expect(proofs.filter((f) => !f.startsWith("crates/srv-core/src/"))).toEqual([]);
    });
});
