// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A release can be held between signing and publishing, to try the signed files on real machines first. This fails if `publish` of
// release-core.yml stops checking for the hold before anything else, if the check lets a held release through, or if a job that
// comes after `publish` could run when it did not succeed.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/release-core.yml"), "utf8").replace(/\r\n/g, "\n");

/** Every job of the workflow, by name. */
const jobs = new Map(
    source
        .slice(source.indexOf("\njobs:\n") + "\njobs:\n".length)
        .split(/^(?=  [a-z][a-z0-9_-]*:\n)/m)
        .filter((block) => /^  [a-z]/.test(block))
        .map((block) => [block.slice(2, block.indexOf(":")), block])
);
const publish = jobs.get("publish");
const steps = publish.slice(publish.indexOf("\n    steps:\n")).split(/^(?=      - )/m).slice(1);

/** The shell of the hold step, as the runner gets it. */
const script = steps[0]
    .slice(steps[0].indexOf("        run: |\n") + "        run: |\n".length)
    .split("\n")
    .filter((line) => line === "" || line.startsWith("          "))
    .map((line) => line.slice(10))
    .join("\n");

/** Run the step with a `gh` that answers `refs` (one per line), or fails. */
function run({ refs = [], fails = false } = {}) {
    const gh = fails ? "gh() { echo 'HTTP 502' >&2; return 1; }" : `gh() { printf '%s\\n' ${refs.map((r) => `'${r}'`).join(" ") || "''"}; }`;
    const input = ["sleep() { :; }", gh, "TAG=v0.60.94", "GITHUB_REPOSITORY=owner/repo", script].join("\n");
    return spawnSync("bash", ["-e"], { input, encoding: "utf8" });
}

describe("release-core.yml: a held release is not published", () => {
    it("checks the hold before every other step of publish, unconditionally", () => {
        expect(steps[0]).toContain("- name: Stop while this release is held");
        expect(steps[0]).not.toMatch(/^        (if|continue-on-error):/m);
        expect(steps[0]).toContain("TAG: v${{ needs.gate.outputs.version }}");
    });

    it("reads the hold when the step runs, not a value the run started with", () => {
        expect(script).toContain("git/matching-refs/heads/");
        expect(steps[0]).not.toContain("vars.");
    });

    it("has no later step that runs after a failed one", () => {
        expect(publish).not.toMatch(/^        if: .*(always\(\)|failure\(\)|cancelled\(\))/m);
    });

    it("publishes when there is no hold", () => {
        expect(run().status).toBe(0);
    });

    it("stops, and says how to go on, while the hold branch exists", () => {
        const held = run({ refs: ["refs/heads/release-hold/v0.60.94"] });
        expect(held.status).toBe(1);
        expect(held.stdout).toContain("release-hold/v0.60.94");
        expect(held.stdout).toContain("Re-run failed jobs");
    });

    it("is not held by another release's branch", () => {
        expect(run({ refs: ["refs/heads/release-hold/v0.60.940"] }).status).toBe(0);
    });

    it("stays held when the hold can't be read", () => {
        const unread = run({ fails: true });
        expect(unread.status).toBe(1);
        expect(unread.stdout).toContain("could not read");
    });

    it("lets no job that comes after publish run unless publish succeeded", () => {
        const after = [...jobs].filter(([, block]) => /^    needs: .*\bpublish\b/m.test(block));
        expect(after.length).toBeGreaterThan(5);
        for (const [name, block] of after) {
            const condition = block.match(/^    if: (.*)$/m)?.[1] ?? "";
            expect(condition, `${name} requires publish`).toContain("needs.publish.result == 'success'");
            // ms-store alone has a second way in, for a Store-listing-only run; that run skips the gate, so publish with it.
            if (name !== "ms-store") expect(condition, `${name} has no other way in`).not.toContain("||");
        }
    });
});
