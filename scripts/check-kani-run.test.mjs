// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { existsSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { problems, proofFiles, proofsIn } from "./check-kani-run.mjs";
import { classifyChanges, classifyPullFiles, classifyQueueEntry, PROOF_INPUTS } from "./ci-classify-changes.mjs";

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

describe("the files whose change runs the proofs", () => {
    const listed = PROOF_INPUTS;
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

describe("a failed proof stops a merge", () => {
    const workflow = (name) => readFileSync(join(ROOT, ".github/workflows", name), "utf8").replace(/\r\n/g, "\n");
    const ci = workflow("ci-pr.yml");
    const kani = workflow("kani-proofs.yml");
    const unrelated = ["crates/srv/src/lib.rs", "crates/srv-core/src/backend/reactive/types_extra.rs", "frontend/app/a.ts", "docs/specs/SPEC_X.md", "README.md"];

    it("on a pull request and in the merge queue, for each listed file, alone or beside others", () => {
        for (const file of PROOF_INPUTS) {
            expect(classifyChanges([file]).proofs, file).toBe(true);
            expect(classifyPullFiles([{ filename: "docs/a.md", patch: "" }, { filename: file, patch: "" }]).proofs, file).toBe(true);
            expect(classifyPullFiles([{ filename: "crates/new.rs", previous_filename: file, patch: "" }]).proofs, `${file} renamed`).toBe(true);
            expect(classifyQueueEntry(["README.md", file]).proofs, file).toBe(true);
        }
    });
    it("and nothing else waits for the proofs", () => {
        for (const file of unrelated) {
            expect(classifyChanges([file]).proofs, file).toBe(false);
            expect(classifyQueueEntry([file]).proofs, file).toBe(false);
        }
    });
    it("runs them when the changed files are not known", () => {
        for (const files of [[], undefined, ["docs/a.md", 7]]) expect(classifyChanges(files).proofs).toBe(true);
        for (const files of [[], undefined, [null, "README.md"]]) expect(classifyQueueEntry(files).proofs).toBe(true);
    });
    it("through a job that CI required needs, with nothing that lets a failure pass", () => {
        const job = /\n  proofs:\n((?: {4}.*\n)+)/.exec(ci)[1];
        expect(job).toMatch(/^ {4}needs: changes$/m);
        expect(job).toMatch(/^ {4}if: \$\{\{ !cancelled\(\) && needs\.changes\.outputs\.proofs != 'false' \}\}$/m);
        expect(job).toMatch(/^ {4}uses: \.\/\.github\/workflows\/kani-proofs\.yml$/m);
        expect(ci).toMatch(/\n  ci-required:\n {4}name: CI required\n {4}needs: \[[^\]]*\bproofs\b[^\]]*\]\n/);
        expect(ci).toContain("proofs: ${{ steps.classify.outputs.proofs }}");
        expect(kani.slice(kani.indexOf("- name: Install Kani"))).not.toContain("continue-on-error");
        // A stopped runner can't hold the queue: a job that calls a workflow takes no limit, so the called one has them.
        expect(kani).toMatch(/^ {4}timeout-minutes: \d+$/m);
        expect(kani).toMatch(/- name: Check the proofs\n {8}timeout-minutes: \d+\n/);
    });
    it("takes the queue's answer from the classifier, and runs them without one", () => {
        const start = ci.indexOf('= "merge_group" ]; then');
        const block = ci.slice(start, ci.indexOf("exit 0", start));
        expect(block).toContain("QUEUE_PROOFS=true");
        expect([...block.matchAll(/QUEUE_PROOFS=false/g)]).toHaveLength(1);
        expect(block).toContain("grep -qx 'proofs=false'");
        expect(block).toMatch(/printf '[^']*cef=%s\\nproofs=%s\\n[^']*' [^\n]*"\$QUEUE_CEF" "\$QUEUE_PROOFS" >>/);
    });
    it("runs them once: only ci-pr.yml starts them for a pull request", () => {
        expect(kani).toMatch(/^ {2}workflow_call:$/m);
        expect(kani).not.toMatch(/^ {2}(pull_request|merge_group|push):/m);
    });
});
