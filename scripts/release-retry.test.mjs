// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { PUBLISH_JOB, RERUN_CONCLUSIONS, decide, failureWindow, loadRules, summary } from "./release-retry.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const rules = loadRules();
const NOW = Date.parse("2026-12-04T12:00:00Z");
const run = (extra = {}) => ({ id: 1, status: "completed", conclusion: "failure", run_attempt: 1, created_at: "2026-12-04T08:00:00Z", html_url: "https://example/run/1", ...extra });
const publishJob = (conclusion) => ({ name: "Release / Publish release", conclusion });
// Unless a case says otherwise, the run stopped before its release was public.
const ask = (failed, extra = {}, all = [publishJob("skipped")]) => decide({ run: run(extra), all, failed, rules, now: NOW });

// One real-looking line for every rule: the test below fails when a rule has none, so a rule is never added without its case.
const SAMPLES = {
    "dmg-resource-busy": "hdiutil: couldn't eject \"disk4\" - Resource busy",
    "registry-rate-limit": "error: toomanyrequests: You have reached your unauthenticated pull rate limit",
    "runner-lost": "The hosted runner lost communication with the server. Anything in your workflow that terminates the runner process, starves it for CPU/Memory, or blocks its network access can cause this error.",
    "compiler-out-of-memory": "rustc-LLVM ERROR: out of memory",
    "spurious-network": "warning: spurious network error (1 tries remaining): [35] SSL connect error",
};

describe("release retry rules", () => {
    it("has a sample for every rule and no sample for a rule that is gone", () => {
        expect(Object.keys(SAMPLES).sort()).toEqual(rules.map((r) => r.id).sort());
    });

    it("each rule matches its sample and no other rule's", () => {
        for (const r of rules) {
            expect(r.re.test(SAMPLES[r.id])).toBe(true);
            for (const other of rules.filter((o) => o.id !== r.id)) expect(other.re.test(SAMPLES[r.id])).toBe(false);
        }
    });

    it("does not match what our own code and tests say", () => {
        for (const text of ["test result: FAILED. 11895 passed; 1 failed", "error[E0308]: mismatched types", "thread 'x' panicked at src/a.rs:1", "Error: Process completed with exit code 1.", "the release is published and cannot be changed"]) {
            expect(rules.some((r) => r.re.test(text))).toBe(false);
        }
    });
});

describe("what part of a log counts", () => {
    const filler = (n) => Array.from({ length: n }, (_, i) => `line ${i}`).join("\n");

    it("ignores a message an earlier try printed and then got past, when the job failed for another reason", () => {
        const log = [SAMPLES["spurious-network"], filler(500), "test result: FAILED. 1 failed", "##[error]Process completed with exit code 101."].join("\n");
        expect(rules.some((r) => r.re.test(failureWindow(log)))).toBe(false);
        expect(ask([{ name: "suite", log }]).action).toBe("leave");
    });

    it("leaves a job whose window holds a recovered warning and then a failure of our own code", () => {
        const log = ["warning: spurious network error (3 tries remaining): [35] SSL connect error", "Downloaded serde v1.0", "error[E0308]: mismatched types", "##[error]Process completed with exit code 101."].join("\n");
        expect(ask([{ name: "build", log }]).action).toBe("leave");
        const tests = ["warning: spurious network error (1 tries remaining): x", "test result: FAILED. 1 passed; 1 failed", "##[error]Process completed with exit code 101."].join("\n");
        expect(ask([{ name: "suite", log: tests }]).action).toBe("leave");
    });

    it("sees our own failing test in a log whose every line starts with a timestamp, as the job-logs API prints it", () => {
        const log = ["2026-12-04T08:00:00.0000000Z warning: spurious network error (1 tries remaining): [35] SSL connect error", "2026-12-04T08:00:01.0000000Z FAIL src/x.test.ts > a thing", "2026-12-04T08:00:02.0000000Z ##[error]Process completed with exit code 1."].join("\n");
        expect(ask([{ name: "suite", log }]).action).toBe("leave");
    });

    it("sees the message when it is what ended the step", () => {
        const log = [filler(500), SAMPLES["spurious-network"], "error: failed to download", "##[error]Process completed with exit code 101.", "post steps", filler(300)].join("\n");
        expect(ask([{ name: "build", log }]).action).toBe("retry");
    });

    it("with no error annotation reads the last lines only", () => {
        const log = [SAMPLES["runner-lost"], filler(300)].join("\n");
        expect(rules.some((r) => r.re.test(failureWindow(log)))).toBe(false);
        expect(rules.some((r) => r.re.test(failureWindow([filler(300), SAMPLES["runner-lost"]].join("\n"))))).toBe(true);
    });
});

describe("release retry decision", () => {
    it("tries again when every failed job matches a rule", () => {
        const d = ask([{ name: "macOS DMG", log: `x\n${SAMPLES["dmg-resource-busy"]}\n` }, { name: "Windows build", log: SAMPLES["compiler-out-of-memory"] }]);
        expect(d.action).toBe("retry");
        expect(d.jobs).toEqual([{ name: "macOS DMG", rule: "dmg-resource-busy" }, { name: "Windows build", rule: "compiler-out-of-memory" }]);
    });

    it("leaves a run red when any failed job has no rule, and names that job", () => {
        const d = ask([{ name: "macOS DMG", log: SAMPLES["dmg-resource-busy"] }, { name: "suite", log: "test result: FAILED. 1 failed" }]);
        expect(d.action).toBe("leave");
        expect(d.reason).toContain("suite");
        expect(d.jobs.find((j) => j.name === "suite").rule).toBeNull();
    });

    it("tries once: not a second attempt, not an old run, not a run that did not fail, not a run with no failed job", () => {
        const failed = [{ name: "j", log: SAMPLES["runner-lost"] }];
        expect(ask(failed, { run_attempt: 2 }).action).toBe("leave");
        expect(ask(failed, { created_at: "2026-12-03T01:00:00Z" }).action).toBe("leave");
        expect(ask(failed, { conclusion: "success" }).action).toBe("leave");
        expect(ask(failed, { status: "in_progress", conclusion: null }).action).toBe("leave");
        expect(ask([]).action).toBe("leave");
    });

    it("the summary names jobs and rules and never repeats a log", () => {
        const d = ask([{ name: "macOS DMG", log: `secret-looking line abc123\n${SAMPLES["dmg-resource-busy"]}` }]);
        const text = summary(d, "https://example/run/1");
        expect(text).toContain("- macOS DMG: dmg-resource-busy");
        expect(text).toContain("trying the failed jobs again (once)");
        expect(text).not.toContain("abc123");
        expect(text).not.toContain("Resource busy");
    });
});

describe("a release that is already public", () => {
    const demo = [{ name: "Release / Build — landing demo bundle", log: SAMPLES["runner-lost"] }];

    it("is left alone when the demo's job lost its runner: a re-run would sign again and `Publish release` would fail", () => {
        const d = ask(demo, {}, [publishJob("success")]);
        expect(d.action).toBe("leave");
        expect(d.reason).toBe("the release is already public");
    });

    it("is not the same as that failure in a run that did not publish, which is still tried again", () => {
        for (const conclusion of ["skipped", "failure"]) expect(ask(demo, {}, [publishJob(conclusion)]).action, conclusion).toBe("retry");
    });

    it("is left alone when a job after the publish fails, the shared image tags' too", () => {
        const d = ask([{ name: "Release / Move the shared image tags", log: SAMPLES["registry-rate-limit"] }], {}, [publishJob("success")]);
        expect(d.action).toBe("leave");
        expect(d.reason).toBe("the release is already public");
    });

    it("is left alone when the run's publish job cannot be found", () => {
        for (const all of [[], [{ name: "Release / Publish the AUR package", conclusion: "success" }]]) {
            const d = ask(demo, {}, all);
            expect(d.action).toBe("leave");
            expect(d.reason).toContain("publish job was not found");
        }
    });

    it("finds the publish job by the name release-core.yml gives it", () => {
        const core = readFileSync(join(ROOT, ".github/workflows/release-core.yml"), "utf8").replace(/\r\n/g, "\n");
        const name = /^  publish:\n    name: (.+)$/m.exec(core)?.[1];
        expect(name).toBeTruthy();
        expect(PUBLISH_JOB.test(`Release / ${name}`)).toBe(true);
        expect(PUBLISH_JOB.test(name)).toBe(true);
    });
});

describe("release-retry.yml", () => {
    const wf = readFileSync(join(ROOT, ".github/workflows/release-retry.yml"), "utf8").replace(/\r\n/g, "\n");

    it("runs on a schedule with an owner, from main, and may write only to actions", () => {
        expect(wf).toMatch(/^# owner: \S/m);
        expect(wf).toMatch(/schedule:/);
        expect(wf).toMatch(/permissions:\n {2}contents: read\n {2}actions: write\n/);
        expect(wf.match(/: write/g)).toHaveLength(1);
        expect(wf).toMatch(/ref: main\n/);
        expect(wf).not.toMatch(/secrets\.|id-token|environment:|pull_request/);
    });

    it("pins its actions by commit", () => {
        const uses = [...wf.matchAll(/uses: (\S+)/g)].map((m) => m[1]);
        expect(uses.length).toBeGreaterThan(0);
        for (const u of uses) expect(u).toMatch(/^actions\/[a-z-]+@[0-9a-f]{40}$/);
    });
});

describe("which jobs are checked", () => {
    it("every conclusion a re-run of the failed jobs would run again is checked against the rules, a timed-out or cancelled job too", () => {
        expect([...RERUN_CONCLUSIONS].sort()).toEqual(["cancelled", "failure", "timed_out"]);
        // a job like that has no matching failure here, so the run is left red rather than retried without looking at it
        expect(ask([{ name: "build", log: SAMPLES["dmg-resource-busy"] }, { name: "macOS test", log: "Error: The operation was canceled." }]).action).toBe("leave");
    });
});
