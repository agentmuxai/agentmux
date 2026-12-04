// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md item 6: every scheduled workflow names the seat that owns it, so a red
// run of it has an owner by default.
const DIR = join(dirname(fileURLToPath(import.meta.url)), "..", ".github", "workflows");
const OWNER = /^# owner: (platform|product) \((Agent[XY])'s seat\)[ \t]*$/m;
const LEADER = { platform: "AgentY", product: "AgentX" };

const workflows = readdirSync(DIR)
    .filter((f) => /\.ya?ml$/.test(f))
    .map((f) => ({ file: f, text: readFileSync(join(DIR, f), "utf8").replace(/\r\n/g, "\n") }));
// `schedule:` as a key of the trigger, at any indent (cli-hook-contract.yml uses four spaces).
const scheduled = workflows.filter((w) => /^[ \t]+schedule:[ \t]*$/m.test(w.text));

describe("scheduled workflows have an owner", () => {
    it("finds the scheduled workflows it is meant to check", () => {
        expect(scheduled.map((w) => w.file)).toEqual(expect.arrayContaining(["release-retry.yml", "release-watch.yml", "ci-nightly-build.yml", "cli-hook-contract.yml", "typing-stress.yml"]));
    });

    it("every scheduled workflow carries `# owner: <seat> (<leader>'s seat)`, and the leader is the seat's", () => {
        expect(scheduled.filter((w) => !OWNER.test(w.text)).map((w) => w.file)).toEqual([]);
        for (const w of scheduled) {
            const [, seat, leader] = w.text.match(OWNER);
            expect([w.file, leader]).toEqual([w.file, LEADER[seat]]);
        }
    });

    it("the owner line is in the header, above the workflow's first key", () => {
        for (const w of scheduled) {
            const firstKey = w.text.search(/^(name|on|permissions|jobs):/m);
            expect([w.file, w.text.search(OWNER) < firstKey]).toEqual([w.file, true]);
        }
    });
});
