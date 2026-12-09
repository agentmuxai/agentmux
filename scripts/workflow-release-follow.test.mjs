// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The release's `follow` job (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md items 2 and 5): once the release is public it asks
// the Homebrew tap to bump its cask and the documentation to deploy, each with a token from the actions broker for that one repository.
// This pins what the job may hold and do, and that a refusal is a warning and never a failed release.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const core = readFileSync(join(ROOT, ".github/workflows/release-core.yml"), "utf8").replace(/\r\n/g, "\n");

/** The text of one top-level job of release-core.yml: from `  <name>:` to the next job's line or comment block. */
function job(name) {
    const start = core.indexOf(`\n  ${name}:\n`);
    expect(start, `job ${name}`).toBeGreaterThan(-1);
    const rest = core.slice(start + 1);
    const next = rest.slice(1).search(/\n {2}(#|[a-z][a-z0-9-]*:)/);
    return next === -1 ? rest : rest.slice(0, next + 1);
}
const steps = (text) => text.split(/\n {6}- /).slice(1).map((s) => `- ${s}`);

describe("release-core.yml: the follow job", () => {
    const follow = job("follow");
    const all = steps(follow);

    it("runs after the release is public, needs nothing but the gate and publish, and holds only what the broker needs", () => {
        expect(follow).toMatch(/\n {4}needs: \[gate, publish\]\n/);
        expect(follow).toContain("if: ${{ !cancelled() && needs.publish.result == 'success' }}");
        expect(follow).toMatch(/\n {4}permissions:\n {6}contents: read\n {6}id-token: write[^\n]*\n {4}env:/);
        expect(follow.match(/: write/g)).toHaveLength(1);
        expect(follow).not.toMatch(/environment:|secrets\.(?!ACTIONS_BROKER_URL)|actions\/checkout|download-artifact|gh release|upload-artifact/);
    });

    it("asks the broker for one token per repository, by the entry that names it, and for nothing else", () => {
        const grants = all.filter((s) => s.includes("actions/actions-broker@main"));
        expect(grants).toHaveLength(2);
        expect(grants[0]).toContain("entry: ci-tap-dispatch");
        expect(grants[1]).toContain("entry: ci-docs-dispatch");
        for (const g of grants) {
            expect(g).toContain("mode: grant");
            expect(g).toContain("broker-url: ${{ secrets.ACTIONS_BROKER_URL }}");
            expect(g).toContain("continue-on-error: true");
        }
    });

    it("sends one repository_dispatch of type release to each of the two repositories with its own token, masked, read from the grant file by env", () => {
        const sends = all.filter((s) => s.includes("/dispatches"));
        expect(sends).toHaveLength(2);
        expect(sends[0]).toContain("TARGET: agentmuxai/homebrew-tap");
        expect(sends[1]).toContain("TARGET: agentmuxai/agentmux-docs");
        for (const s of sends) {
            expect(s).toContain("continue-on-error: true");
            expect(s).toContain("GRANT_FILE: ${{ steps.");
            expect(s).toContain('echo "::add-mask::$token"');
            expect(s).toContain('GH_TOKEN="$token" gh api --method POST');
            expect(s).toContain("event_type=release");
            expect(s).toContain('client_payload[version]="${VERSION}"');
            // the token is on the one command that sends, never exported to the job or written to a file
            expect(s).not.toMatch(/GITHUB_ENV|GITHUB_OUTPUT|export GH_TOKEN/);
        }
        // each send runs only when its own grant succeeded
        expect(sends[0]).toContain("steps.tap_grant.outcome == 'success'");
        expect(sends[1]).toContain("steps.docs_grant.outcome == 'success'");
    });

    it("no step of it can fail the release: a refused grant or dispatch is a warning, and the last step never exits non-zero on a missing run", () => {
        for (const s of all.filter((x) => /actions-broker@main|\/dispatches/.test(x))) expect(s).toContain("continue-on-error: true");
        const last = all[all.length - 1];
        expect(last).toContain("See that each started its run");
        expect(last).toContain("set -uo pipefail");
        expect(last).not.toMatch(/exit [1-9]/);
        expect(last).toContain("::warning::");
        // it reads the targets' public run lists with the job's read-only token, and finds the run by its event and time
        expect(last).toContain("GH_TOKEN: ${{ github.token }}");
        expect(last).toContain("event=repository_dispatch");
        expect(last).toContain("agentmuxai/homebrew-tap bump.yml");
        expect(last).toContain("agentmuxai/agentmux-docs deploy.yml");
    });

    it("does not put a value it did not make into script text: the version and the targets reach the shell through env", () => {
        for (const s of all.filter((x) => x.includes("run: |"))) {
            const body = s.slice(s.indexOf("run: |"));
            expect(body).not.toContain("${{");
        }
    });
});

describe("release-core.yml: what waits for the follow job, and what does not", () => {
    it("the channel check starts after it and still runs when it did not succeed", () => {
        const channels = job("channels");
        expect(channels).toMatch(/\n {4}needs: \[gate, publish, publish-linux-repo, publish-aur, follow\]\n/);
        expect(channels).toContain("if: ${{ !cancelled() && needs.publish.result == 'success' }}");
    });

    it("the publish job does not need it: a release is published whether or not the tap and the docs are asked", () => {
        const publish = job("publish");
        expect(publish).not.toMatch(/needs:[^\n]*follow/);
    });
});
