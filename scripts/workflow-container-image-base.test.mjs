// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The image build's second attempt takes its base images from another registry, because the first one can refuse for
// hours. This runs that step's own shell against the real Dockerfile: a renamed build argument or a moved base would
// otherwise leave the second attempt asking the same registry again, and only a refused release would show it.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(ROOT, path), "utf8").replace(/\r\n/g, "\n");

describe("container-image.yml: the second attempt's base images", () => {
    it("are the Dockerfile's own pins, from another registry", () => {
        const workflow = read(".github/workflows/container-image.yml");
        const step = /- name: Take the base images from another registry\n[\s\S]*?run: \|\n((?: {10}.*\n)+)/.exec(workflow);
        const script = step[1].replace(/^ {10}/gm, "");
        const out = spawnSync("bash", ["-e"], { input: `GITHUB_OUTPUT=$(mktemp)\n${script}cat "$GITHUB_OUTPUT"\n`, cwd: ROOT, encoding: "utf8" });

        const pins = read("docker/Dockerfile.agent-agentmux").match(/^ARG (?:RUST|NODE)_IMAGE=\S+@sha256:[0-9a-f]{64}$/gm);
        expect(pins).toHaveLength(2);
        const elsewhere = pins.map((p) => p.slice("ARG ".length).replace("public.ecr.aws/docker/", "mirror.gcr.io/"));
        expect(out.stdout.trim().split("\n")).toEqual(["args<<EOF", ...elsewhere, "EOF"]);
        expect(workflow).toContain("build-args: ${{ steps.elsewhere.outputs.args }}");
    });
});
