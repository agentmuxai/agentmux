// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The release is uploaded as a draft and published in one step, because a published release can't be changed
// (its files and its tag are fixed once it is out). This fails if the publish step creates the release
// published, publishes before the files are in, or touches a release that is already published.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/release-core.yml"), "utf8").replace(/\r\n/g, "\n");
const start = source.indexOf("      - name: Create GitHub Release");
const step = source.slice(start, source.indexOf("\n      # ", start + 1));

describe("release-core.yml publish step", () => {
    it("is found", () => {
        expect(start).toBeGreaterThan(-1);
        expect(step).toContain("gh release create");
    });

    it("creates the release as a draft, on a tag that exists", () => {
        const create = step.slice(step.indexOf("gh release create"), step.indexOf("dist-flat/*", step.indexOf("gh release create")));
        expect(create).toContain("--draft");
        expect(create).toContain("--verify-tag");
    });

    it("publishes only after the files are in", () => {
        expect(step.indexOf("--draft=false")).toBeGreaterThan(step.indexOf("gh release create"));
        expect(step.indexOf("--draft=false")).toBeGreaterThan(step.indexOf("gh release upload"));
        expect(step.match(/--draft=false/g)).toHaveLength(1);
    });

    it("stops with a clear message on a release that is already published with different files", () => {
        const published = step.indexOf("cannot be changed; cut a new version");
        expect(published).toBeGreaterThan(-1);
        expect(published).toBeLessThan(step.indexOf("gh release upload"));
        expect(step.slice(published, published + 80)).toContain("exit 1");
    });

    it("goes on, with no write call, when the published files are this run's own", () => {
        const same = step.indexOf("nothing to upload");
        expect(same).toBeGreaterThan(-1);
        expect(same).toBeLessThan(step.indexOf("gh release upload"));
        // every file of the run, compared by digest with the published asset of the same name; no manifest is a mismatch
        expect(step).toContain("sha256sum");
        expect(step).toContain("release-manifest");
        expect(step).toContain("publish=no");
        expect(step).toMatch(/if \[ "\$publish" = yes \]; then\n\s+gh release edit/);
    });

    // The end of the step, run with a `gh` that answers with these published tags.
    const bash = process.platform === "win32" ? "C:/Program Files/Git/bin/bash.exe" : "bash";
    const publishWith = (published, tag) => {
        const tail = step.slice(step.indexOf("          # GitHub makes a newly published release"));
        const end = tail.indexOf("\n          fi\n", tail.indexOf('if [ "$publish" = yes ]; then')) + "\n          fi\n".length;
        const stub = `gh() { if [ "$1" = api ]; then printf '%s\\n' ${published.join(" ")}; else echo "gh $*"; fi; }`;
        const script = ["set -euo pipefail", stub, `TAG=${tag} publish=yes GITHUB_REPOSITORY=o/r`, tail.slice(0, end)].join("\n");
        const run = spawnSync(bash, ["-c", script], { encoding: "utf8" });
        expect(run.status, run.stderr).toBe(0);
        return run.stdout.split("\n").find((line) => line.startsWith("gh release edit"));
    };

    it.skipIf(process.platform === "win32" && !existsSync(bash))("does not make a release the latest when a newer one is already published", () => {
        expect(publishWith(["v0.60.87", "v0.60.85"], "v0.60.86")).toBe("gh release edit v0.60.86 --draft=false --latest=false --repo o/r");
        expect(publishWith(["v0.60.87", "v0.60.9"], "v0.60.100")).toBe("gh release edit v0.60.100 --draft=false --repo o/r");
        // A release that is not a version sorts after "v", and is not a newer one.
        expect(publishWith(["v0.60.85", "widgets-2"], "v0.60.86")).toBe("gh release edit v0.60.86 --draft=false --repo o/r");
    });

    it("reads the release list a hundred to a page", () => {
        expect(step).toContain("releases?per_page=100");
    });
});
