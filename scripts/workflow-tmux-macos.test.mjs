// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// tmux-tests.yml has no macOS job: the macOS legs of ci-nightly-build.yml run the same real-tmux tests. A missing tmux fails
// them under CI (require_tmux!), so what can go unseen is the legs no longer running those crates.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (file) => readFileSync(join(ROOT, ".github/workflows", file), "utf8").replace(/\r\n/g, "\n");

describe("the real-tmux tests on macOS", () => {
    const nightly = read("ci-nightly-build.yml");

    it("are run by the nightly's macOS legs: tmux installed, the server core in `srv`, the testkit in `rest`", () => {
        expect(nightly).toMatch(/- os: macos-latest\n {12}mode: test\n {12}group: srv\n/);
        expect(nightly).toMatch(/- os: macos-latest\n {12}mode: test\n {12}group: rest\n/);
        expect(nightly).toMatch(/^ +run: brew install .*\btmux\b/m);
        expect(nightly).toMatch(/^ +cargo nextest run -p agentmux-srv-core -p agentmux-srv /m);
        expect(nightly).toMatch(/left_out=\(--exclude agentmux-srv-core --exclude agentmux-srv\)\n/);
        expect(nightly).not.toMatch(/--exclude agentmux-tmux-testkit/);
    });

    it("are not run a second time by tmux-tests.yml, whose cold macOS build was cut every night", () => {
        expect(read("tmux-tests.yml")).not.toMatch(/macos-latest/);
    });
});
