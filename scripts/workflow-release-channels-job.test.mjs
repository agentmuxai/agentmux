// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The release's last job reads every channel after the release is out (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md item 1).
// It must come after what puts the release on each channel, must read only, and must say which channel is behind.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/release-core.yml"), "utf8").replace(/\r\n/g, "\n");
const start = source.search(/^ {2}channels:\n/m);
const job = start < 0 ? "" : source.slice(start);

describe("release-core.yml: the channels job", () => {
    it("is the last job, after the release is published and the Linux repositories are", () => {
        expect(start).toBeGreaterThan(0);
        expect(job).toMatch(/needs: \[gate, publish, publish-linux-repo, publish-aur, follow\]/);
        expect(job).toMatch(/if: \$\{\{ !cancelled\(\) && needs\.publish\.result == 'success' \}\}/);
        // nothing after it
        expect(job.slice(10)).not.toMatch(/^ {2}[a-z][a-z-]*:\n {4}(name|needs|if|uses|runs-on):/m);
    });

    it("only reads: no environment, no secret, no identity token, a read-only token", () => {
        expect(job).not.toMatch(/^ {4}environment:/m);
        expect(job).not.toMatch(/secrets\./);
        expect(job).not.toMatch(/id-token:/);
        expect(job).toMatch(/permissions:\n {6}contents: read/);
        expect(job).not.toMatch(/(contents|packages|actions|issues|pull-requests): write/);
    });

    it("reports a Linux repository publisher that is switched off as off, in the release and in the watch", () => {
        expect(job).toContain("LINUX_REPO_ROLE: ${{ vars.LINUX_REPO_ROLE }}");
        expect(job).toContain("--off linux-repositories=LINUX_REPO_ROLE");
        const watch = readFileSync(join(ROOT, ".github/workflows/release-watch.yml"), "utf8");
        expect(watch).toContain("LINUX_REPO_ROLE: ${{ vars.LINUX_REPO_ROLE }}");
        expect(watch).toContain("--off linux-repositories=LINUX_REPO_ROLE");
    });

    it("waits up to 30 minutes inside a job limit that is longer, and makes every channel required but the AUR", () => {
        expect(job).toMatch(/--wait-minutes 30\b/);
        // The AUR is a third party's server, and its package is pushed from a job that holds a key: it is named, never a red release.
        expect([...job.matchAll(/--advisory (\S+)/g)].map((m) => m[1])).toEqual(["aur"]);
        const limit = Number(/timeout-minutes: (\d+)/.exec(job)?.[1]);
        expect(limit).toBeGreaterThan(30);
    });

    it("pins its actions by commit, like the signing jobs", () => {
        const uses = [...job.matchAll(/uses: (\S+)/g)].map((m) => m[1]);
        expect(uses.length).toBeGreaterThan(0);
        for (const u of uses) expect(u).toMatch(/^actions\/[a-z-]+@[0-9a-f]{40}$/);
    });

    it("takes the script from the commit the run was created for and writes the lines to the run summary", () => {
        expect(job).toMatch(/ref: \$\{\{ github\.sha \}\}/);
        expect(job).toContain("GITHUB_STEP_SUMMARY");
        expect(job).toContain("exit \"$status\"");
    });
});

describe("release-watch.yml: the scheduled watcher", () => {
    const watch = readFileSync(join(ROOT, ".github/workflows/release-watch.yml"), "utf8").replace(/\r\n/g, "\n");

    it("runs every 30 minutes, names its owner, and keeps one issue", () => {
        expect(watch).toMatch(/^# owner: \S/m);
        expect(watch).toMatch(/cron: '\d+,\d+ \* \* \* \*'/);
        expect(watch).toContain("gh issue edit");
        expect(watch).toContain("gh issue close");
        expect(watch).toMatch(/group: release-watch\n\s+cancel-in-progress: false/);
    });

    it("reads and writes one issue only: no secret, no environment, no identity token, no write to contents", () => {
        expect(watch).toMatch(/permissions:\n {2}contents: read\n {2}issues: write\n/);
        expect(watch).not.toMatch(/secrets\./);
        expect(watch).not.toMatch(/^ {4}environment:/m);
        expect(watch).not.toMatch(/id-token:/);
        expect(watch).not.toMatch(/(contents|actions|pull-requests|packages): write/);
    });

    it("pins its actions by commit", () => {
        const uses = [...watch.matchAll(/uses: (\S+)/g)].map((m) => m[1]);
        expect(uses.length).toBeGreaterThan(0);
        for (const u of uses) expect(u).toMatch(/^actions\/[a-z-]+@[0-9a-f]{40}$/);
    });

    it("runs the scripts of the default branch, not of a ref a trigger names", () => {
        expect(watch).toMatch(/ref: main$/m);
        // The checkout retries repeat the same ref: every ref in this watcher is main.
        expect([...watch.matchAll(/^\s*ref:\s*(.+)$/gm)].map((m) => m[1].trim()).filter((v) => v !== "main")).toEqual([]);
        expect(watch).not.toMatch(/pull_request/);
        expect(watch).not.toMatch(/github\.event\.(inputs|client_payload)/);
    });
});
