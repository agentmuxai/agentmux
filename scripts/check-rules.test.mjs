// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { changedRules, check, evidenceTouched } from "./check-rules.mjs";

const PAGE = "docs/rules/doors.md";
const CODE = "crates/a/src/door.rs";
const TESTS = "crates/a/src/door_tests.rs";
const SPEC = "docs/specs/SPEC_DOORS.md";

const rule = (id, sentence, place = `${CODE}::open`, evidence = `${TESTS}::a_locked_door_stays_shut`) =>
    `### ${id}\n\n${sentence}\n\n- **Why:** It keeps people out.\n- **Without it:** Anyone walks in.\n- **Place:** \`${place}\`\n- **Evidence:** \`${evidence}\`\n`;

const good = {
    [PAGE]: `# Doors\n\n${rule("DOOR-1", "A locked door opens only with its key.")}\n## Retired numbers\n\n- DOOR-2: doors had bells.\n`,
    [CODE]: "/// Opens a door.\npub fn open(key: Key) -> bool {\n    // DOOR-1: A locked door opens only with its key.\n    key.fits()\n}\n",
    [TESTS]: "#[test]\nfn a_locked_door_stays_shut() {\n    assert!(!open(Key::wrong()));\n}\n",
    [SPEC]: "# Doors\n\n**Rule numbers:** DOOR-1, DOOR-2\n",
};

function problems(changes = {}) {
    const files = { ...good, ...changes };
    const has = (end) => Object.keys(files).filter((f) => files[f] !== null && f.endsWith(end));
    return check({ read: (path) => files[path] ?? null, pages: has("doors.md"), naming: has(".rs"), specs: [SPEC], areas: ["DOOR"] }).problems;
}

describe("check-rules", () => {
    it("passes when the page, the code, the test and the spec agree", () => {
        expect(problems()).toEqual([]);
        const wrapped = good[CODE].replace("door opens only", "door\n    // opens only");
        expect(problems({ [CODE]: wrapped }), "a sentence may go on to the next line").toEqual([]);
    });

    it("fails when the sentence is changed on one side only", () => {
        expect(problems({ [CODE]: good[CODE].replace("only with its key", "with any key") }).join()).toMatch(/door\.rs:3: DOOR-1 differs from its page/);
        expect(problems({ [PAGE]: good[PAGE].replace("only with its key", "with any key") }).join()).toMatch(/door\.rs:3: DOOR-1 differs from its page/);
    });

    it("fails when the test is deleted, commented out or no longer a test", () => {
        expect(problems({ [TESTS]: "" }).join()).toMatch(/evidence of DOOR-1, .*a_locked_door_stays_shut, doesn't exist/);
        expect(problems({ [TESTS]: good[TESTS].replace(/^/gm, "// ") }).join()).toMatch(/doesn't exist/);
        expect(problems({ [TESTS]: good[TESTS].replace("#[test]\n", "") }).join()).toMatch(/is not a test or a proof/);
    });

    it("fails when #[test] stands only in a comment", () => {
        for (const above of ["// #[test]\n", "/// Lost its #[test] in a merge.\n", "#[allow(dead_code)] // was #[test]\n"]) {
            expect(problems({ [TESTS]: good[TESTS].replace("#[test]\n", above) }).join(), above).toMatch(/is not a test or a proof/);
        }
    });

    it("fails when the test is ignored, and not when a comment names #[ignore]", () => {
        for (const ignored of ["#[ignore]\n", '#[ignore = "slow"]\n']) {
            expect(problems({ [TESTS]: good[TESTS].replace("#[test]\n", `#[test]\n${ignored}`) }).join(), ignored).toMatch(/is ignored, so nothing runs it/);
        }
        expect(problems({ [TESTS]: good[TESTS].replace("#[test]\n", "// Never #[ignore] this one.\n#[test]\n") })).toEqual([]);
    });

    it("fails when the place is gone or the line stands somewhere else", () => {
        expect(problems({ [CODE]: good[CODE].replace("fn open", "fn unlock") }).join()).toMatch(/the place of DOOR-1, .*doesn't exist/);
        const moved = good[CODE].replace("    // DOOR-1: A locked door opens only with its key.\n", "") + "\nfn other() {\n    // DOOR-1: A locked door opens only with its key.\n}\n";
        expect(problems({ [CODE]: moved }).join()).toMatch(/door\.rs::open doesn't carry the line of DOOR-1/);
    });

    it("fails on a number that is unknown, retired or used twice", () => {
        expect(problems({ [TESTS]: `// See DOOR-9.\n${good[TESTS]}` }).join()).toMatch(/door_tests\.rs:1: DOOR-9 is on no page/);
        expect(problems({ [TESTS]: `// See DOOR-2.\n${good[TESTS]}` }).join()).toMatch(/DOOR-2 is retired/);
        expect(problems({ [SPEC]: "**Rule numbers:** DOOR-1, DOOR-9\n" }).join()).toMatch(/SPEC_DOORS\.md:1: DOOR-9 is on no page/);
        expect(problems({ [PAGE]: good[PAGE].replace("## Retired", `${rule("DOOR-1", "A door has a key.")}\n## Retired`) }).join()).toMatch(/DOOR-1 is used twice/);
        expect(problems({ [PAGE]: good[PAGE].replace("- DOOR-2:", "- DOOR-1:") }).join()).toMatch(/DOOR-1 is retired, and it is still a rule/);
    });

    it("fails when an area's page is gone, and when a page's area is not on the list", () => {
        expect(problems({ [PAGE]: null }).join()).toMatch(/no page has a rule of DOOR.*door\.rs:3: DOOR-1 is on no page/);
        expect(problems({ [PAGE]: good[PAGE].replace("## Retired", `${rule("GATE-1", "A gate shuts by itself.")}\n## Retired`) }).join()).toMatch(/GATE is not in AREAS/);
    });

    it("names the rules whose test a change touches, also when it only removes a line", () => {
        const { rules } = check({ read: (path) => good[path] ?? null, pages: [PAGE], naming: [], areas: ["DOOR"] });
        const diff = (hunk) => `diff --git a/${TESTS} b/${TESTS}\n--- a/${TESTS}\n+++ b/${TESTS}\n${hunk}\n`;
        const touched = (hunk) => evidenceTouched(rules, (path) => good[path] ?? null, diff(hunk));
        expect(touched("@@ -2,3 +2,2 @@")).toEqual(["DOOR-1"]);
        expect(touched("@@ -4,1 +4,6 @@"), "a new test below it").toEqual([]);
    });

    it("lists what changed between two versions of the pages", () => {
        const now = good[PAGE].replace("only with its key", "with any key").replace("## Retired", `${rule("DOOR-3", "A door has a number.")}\n## Retired`);
        expect(changedRules([[PAGE, good[PAGE]]], [[PAGE, now]])).toEqual(["DOOR-1 changed: A locked door opens with any key.", "DOOR-3 new: A door has a number."]);
        expect(changedRules([[PAGE, good[PAGE]]], [[PAGE, "## Retired numbers\n\n- DOOR-1: gone.\n"]])).toEqual(["DOOR-1 retired: A locked door opens only with its key."]);
    });
});
