// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { WATCHED, cronMatches, cronsOf, decide, latestSlot, previousSlot } from "./schedule-watchdog.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (p) => readFileSync(join(ROOT, p), "utf8").replace(/\r\n/g, "\n");
const at = (iso) => new Date(iso);

describe("cron slots", () => {
    it("matches a daily, a stepped and a weekly cron on the minute they name", () => {
        expect(cronMatches("7 7 * * *", at("2026-12-07T07:07:00Z"))).toBe(true);
        expect(cronMatches("7 7 * * *", at("2026-12-07T07:08:00Z"))).toBe(false);
        expect(cronMatches("41 */6 * * *", at("2026-12-07T12:41:00Z"))).toBe(true);
        expect(cronMatches("41 */6 * * *", at("2026-12-07T13:41:00Z"))).toBe(false);
        expect(cronMatches("11,41 * * * *", at("2026-12-07T05:41:00Z"))).toBe(true);
        // 2026-12-07 is a Monday
        expect(cronMatches("7 9 * * 1", at("2026-12-07T09:07:00Z"))).toBe(true);
        expect(cronMatches("7 9 * * 1", at("2026-12-08T09:07:00Z"))).toBe(false);
        expect(cronMatches("7 9 * * 7", at("2026-12-06T09:07:00Z"))).toBe(true);
    });

    it("finds the latest slot at or before now", () => {
        expect(previousSlot("41 */6 * * *", at("2026-12-07T13:20:00Z")).toISOString()).toBe("2026-12-07T12:41:00.000Z");
        expect(previousSlot("7 7 * * *", at("2026-12-07T07:07:30Z")).toISOString()).toBe("2026-12-07T07:07:00.000Z");
        expect(previousSlot("7 7 * * *", at("2026-12-07T07:06:59Z")).toISOString()).toBe("2026-12-06T07:07:00.000Z");
        expect(latestSlot(["7 7 * * *", "41 */6 * * *"], at("2026-12-07T08:00:00Z")).toISOString()).toBe("2026-12-07T07:07:00.000Z");
    });

    it("refuses a cron it does not understand rather than guessing", () => {
        expect(() => cronMatches("0 0 * * MON", at("2026-12-07T00:00:00Z"))).toThrow(/unsupported/);
        expect(() => cronMatches("0 0 * *", at("2026-12-07T00:00:00Z"))).toThrow(/unsupported/);
    });

    it("reads the cron lines of a workflow and not its comments", () => {
        const yml = "on:\n  schedule:\n    - cron: '41 */6 * * *' # every six hours\n    # - cron: '0 0 * * *'\n    - cron: \"7 9 * * 1\"\n";
        expect(cronsOf(yml)).toEqual(["41 */6 * * *", "7 9 * * 1"]);
    });
});

describe("decide", () => {
    const crons = ["41 */6 * * *"];
    const noRun = () => false;
    const ran = () => true;

    it("starts a workflow whose slot is past the grace and which has no run since it", () => {
        const v = decide({ crons, now: at("2026-12-07T14:45:00Z"), graceHours: 2, ranSince: noRun });
        expect(v.dispatch).toBe(true);
        expect(v.slot.toISOString()).toBe("2026-12-07T12:41:00.000Z");
    });

    it("waits within the grace, and does nothing when a run (any event) exists since the slot", () => {
        expect(decide({ crons, now: at("2026-12-07T14:20:00Z"), graceHours: 2, ranSince: noRun })).toMatchObject({ dispatch: false, reason: "within the grace" });
        expect(decide({ crons, now: at("2026-12-07T14:45:00Z"), graceHours: 2, ranSince: ran })).toMatchObject({ dispatch: false, reason: "ran since the slot" });
    });

    it("asks about the runs since the latest slot, not an older one, and asks once the grace has passed", () => {
        const asked = [];
        decide({ crons, now: at("2026-12-07T14:45:00Z"), graceHours: 2, ranSince: (slot) => (asked.push(slot.toISOString()), false) });
        expect(asked).toEqual(["2026-12-07T12:41:00.000Z"]);
        const early = [];
        decide({ crons, now: at("2026-12-07T13:00:00Z"), graceHours: 2, ranSince: (slot) => (early.push(slot), false) });
        expect(early).toEqual([]);
    });

    it("is idempotent: after the watchdog starts a run, the next call finds a run since the slot", () => {
        const runs = [];
        const ranSince = (slot) => runs.some((created) => created >= slot.getTime());
        const now = at("2026-12-07T14:45:00Z");
        expect(decide({ crons, now, graceHours: 2, ranSince }).dispatch).toBe(true);
        runs.push(now.getTime()); // the dispatched run
        expect(decide({ crons, now: at("2026-12-07T15:15:00Z"), graceHours: 2, ranSince }).dispatch).toBe(false);
    });
});

describe("the workflows it watches", () => {
    it("each has a cron, a workflow_dispatch trigger, and the inputs a started run needs", () => {
        for (const { file, inputs } of WATCHED) {
            const yml = read(`.github/workflows/${file}`);
            expect(cronsOf(yml).length, file).toBeGreaterThan(0);
            expect(yml, file).toMatch(/^ {2}workflow_dispatch:/m);
            for (const input of Object.keys(inputs)) expect(yml, `${file} input ${input}`).toContain(`${input}:`);
        }
    });

    it("the clean-up is started for real (its dispatch default is a dry run)", () => {
        expect(WATCHED.find((w) => w.file === "actions-cache-cleanup.yml").inputs).toEqual({ dry_run: "false" });
    });

    it("leaves a nightly to GitHub for as long as GitHub is usually late, and makes up for one that never came the same day", () => {
        for (const file of ["ci-nightly-build.yml", "ci-nightly-artifacts.yml"]) {
            const crons = cronsOf(read(`.github/workflows/${file}`));
            const { graceHours } = WATCHED.find((w) => w.file === file);
            const slot = latestSlot(crons, at("2026-12-27T12:00:00Z"));
            const after = (hours) => decide({ crons, now: new Date(slot.getTime() + hours * 3600_000), graceHours, ranSince: () => false });
            expect(after(8.85).dispatch, `${file}: GitHub's own run is still likely`).toBe(false);
            expect(after(9.5), file).toMatchObject({ dispatch: true, slot });
        }
    });

    it("the watchdog workflow names its owner, escapes the plus in the CI name it follows, and can start workflows", () => {
        const yml = read(".github/workflows/schedule-watchdog.yml");
        expect(yml.split("\n")[0]).toMatch(/^# owner: /);
        expect(yml).toMatch(/workflows: \['CI \(PR\) — compile tests \\\+ run'\]/);
        expect(yml).toMatch(/^ {2}actions: write$/m);
        expect(yml).toMatch(/node scripts\/schedule-watchdog\.mjs/);
        expect(yml).toMatch(/concurrency:\n\s+group: schedule-watchdog\n\s+cancel-in-progress: false/);
    });

    it("no scheduled cron of ours sits on :00 or :30, where GitHub drops runs first", () => {
        const dir = join(ROOT, ".github/workflows");
        for (const file of readdirSync(dir).filter((f) => f.endsWith(".yml"))) {
            for (const cron of cronsOf(read(`.github/workflows/${file}`))) {
                const minute = cron.trim().split(/\s+/)[0];
                expect(minute, `${file}: ${cron}`).not.toMatch(/(^|,)(0|30)(,|$)/);
            }
        }
    });

    it("a workflow_run list names no pattern character unescaped (a `+` there means one or more of the character before it)", () => {
        const dir = join(ROOT, ".github/workflows");
        for (const file of readdirSync(dir).filter((f) => f.endsWith(".yml"))) {
            const yml = read(`.github/workflows/${file}`);
            for (const m of yml.matchAll(/^\s+workflows: \[(.*)\]\s*$/gm)) {
                const names = m[1].replace(/\\[+?*\[\]!]/g, "");
                expect(names, `${file}: ${m[1]}`).not.toMatch(/[+?*[\]!]/);
            }
        }
    });
});
