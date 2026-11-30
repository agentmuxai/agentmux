// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The two shell patterns that read a release commit's subject: the tag detector in nightly-release.yml
// (a grep) and the stable-build guard (a case). Each is taken out of its file and run in bash on sample
// subjects, so a change to either keeps the forms it accepts and refuses.

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = (file) => fileURLToPath(new URL(file, import.meta.url));
const WORKFLOW = readFileSync(here("../.github/workflows/nightly-release.yml"), "utf8").replace(/\r\n/g, "\n");
const GUARD = readFileSync(here("./guard-stable-build.sh"), "utf8").replace(/\r\n/g, "\n");

/** The detector's grep, exactly as the workflow has it: `grep -m1 -E $'...'`. */
const DETECTOR = /grep -m1 -E (\$'(?:[^'\\]|\\.)*')/.exec(WORKFLOW)?.[1];

/** The guard's check of the subject, from the `form=` line through `esac`. */
const GUARD_CHECK = /(form=\$subject[\s\S]*?\nesac\n)/.exec(GUARD)?.[1];

function bash(script, env) {
    try {
        return { code: 0, out: execFileSync("bash", ["-c", script], { env: { ...process.env, ...env }, encoding: "utf8" }) };
    } catch (e) {
        return { code: e.status ?? 1, out: String(e.stdout ?? "") };
    }
}

/** Whether the tag detector takes `subject` as a release commit. */
const detected = (subject) => bash(`printf 'abc123\\t%s\\n' "$SUBJECT" | grep -m1 -E ${DETECTOR}`, { SUBJECT: subject }).code === 0;

/** Whether the stable-build guard takes `subject` as a release commit. */
const guarded = (subject) =>
    bash(`refuse() { echo REFUSED; exit 1; }\nsubject="$SUBJECT"\n${GUARD_CHECK}\necho OK`, { SUBJECT: subject }).out.trim() === "OK";

const ACCEPTED = [
    "chore: release v0.60.45",
    "AgentY@narko: chore: release v0.60.45 (#8436)",
    "release v0.60.46 (patch)",
    "release v0.60.46 (minor) (#8500)",
    "Loap-3@narko: release v1.2.3 (major)",
    "Manoz@Area54: release v1.2.3 (patch) (#12)",
];

describe("the patterns are found in their files", () => {
    it("has both", () => {
        expect(DETECTOR).toBeTruthy();
        expect(GUARD_CHECK).toBeTruthy();
    });
});

describe("the tag detector", () => {
    it.each(ACCEPTED)("takes %s", (subject) => {
        expect(detected(subject)).toBe(true);
    });

    it.each([
        "release v1.2.3 (patch) follow-up",
        "AgentY@narko: release v1.2.3 (minor) and more",
        "release v1.2.3 (patch) (#12) extra",
        "release v1.2.3",
        "release v1.2.3 (huge)",
        "Merge pull request #1983 from x/release-v0.50.3",
        "fix: mention release v1.2.3 (patch) in the docs",
    ])("refuses %s", (subject) => {
        expect(detected(subject)).toBe(false);
    });
});

describe("the stable-build guard", () => {
    it.each(ACCEPTED)("takes %s", (subject) => {
        expect(guarded(subject)).toBe(true);
    });

    it.each(["release v1.2.3", "fix: something else", "AgentY@narko: fix: something else", "not an agent: chore: release v1.2.3", "Merge pull request #1983 from x/release-v0.50.3"])(
        "refuses %s",
        (subject) => {
            expect(guarded(subject)).toBe(false);
        },
    );
});
