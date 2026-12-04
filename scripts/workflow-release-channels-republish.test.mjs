// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// release-channels.yml sends a published release to one channel again (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md item 3).
// Guarantee 6 of the spec: every channel the ledger reads has a line there saying what repairs it, and an `option` line is a real
// choice of the workflow. Plus what the workflow may not do: send anything before its checks, take a tag into a script as text.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { CHANNELS } from "./release-channels.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/release-channels.yml"), "utf8").replace(/\r\n/g, "\n");

describe("release-channels.yml: one channel again, after the checks", () => {
    const lines = Object.fromEntries([...source.matchAll(/^# channel ([a-z-]+): (.+)$/gm)].map((m) => [m[1], m[2]]));
    const options = [...(/options:\n((?: {10}- .+\n)+)/.exec(source)?.[1] ?? "").matchAll(/- (\S+)/g)].map((m) => m[1]);

    it("says what repairs every channel the ledger reads, and nothing the ledger does not read", () => {
        expect(Object.keys(lines).sort()).toEqual([...CHANNELS].sort());
    });

    it("an `option` channel is a choice of the workflow, and every choice but verify-only is an `option` channel", () => {
        const optionChannels = Object.entries(lines).filter(([, v]) => v.startsWith("option")).map(([k]) => k);
        expect(options.filter((o) => o !== "verify-only").sort()).toEqual(optionChannels.sort());
        expect(options).toContain("verify-only");
    });

    it("sends nothing before the manifest and the files have been checked, and only from main", () => {
        const job = (name) => source.slice(source.search(new RegExp(`^ {2}${name}:\n`, "m")));
        expect(job("linux-repositories")).toMatch(/needs: verify/);
        expect(source).toMatch(/verify:\n(?:.*\n)*? {4}if: \$\{\{ github\.ref == 'refs\/heads\/main' \}\}/);
        expect(source).toContain("scripts/release-manifest.mjs verify");
        expect(source).toContain("--only github-release");
    });

    it("sends a channel only through a workflow of main, and holds an identity token only in that job", () => {
        expect(source).toMatch(/uses: agentmuxai\/agentmux\/\.github\/workflows\/publish-linux-repo\.yml@main/);
        expect([...source.matchAll(/id-token: write/g)]).toHaveLength(1);
        expect(source).not.toMatch(/secrets\./);
        expect(source).not.toMatch(/^ {4}environment:/m);
    });

    it("never puts an input into a script's text: inputs reach the shell through env only", () => {
        const runs = [...source.matchAll(/run: \|\n((?: {10}.*\n|\n)+)/g)].map((m) => m[1]).join("\n");
        expect(runs).not.toMatch(/\$\{\{/);
        expect(source).toMatch(/TAG: \$\{\{ inputs\.tag \}\}/);
    });

    it("reads again only the channel that was sent, never every channel (an older tag is not the updater's latest)", () => {
        const ledger = source.slice(source.search(/^ {2}ledger:\n/m));
        expect(ledger).toContain("CHANNEL: ${{ inputs.channel }}");
        expect(ledger).toContain('--only "$only"');
        expect(ledger).toContain("only=github-release");
        expect(ledger).not.toContain("--advisory");
    });

    it("pins its actions by commit", () => {
        for (const m of source.matchAll(/uses: (\S+)/g)) expect(m[1]).toMatch(/^(actions\/[a-z-]+@[0-9a-f]{40}|agentmuxai\/agentmux\/\.github\/workflows\/[a-z-]+\.yml@main)$/);
    });
});
