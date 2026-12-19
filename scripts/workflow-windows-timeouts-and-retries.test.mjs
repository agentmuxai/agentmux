// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A workflow job on windows-latest needs a timeout-minutes so a hung runner ends at about twice the job's normal run
// instead of GitHub's default hour. A job that runs on windows-latest, or is on the release/publish path, retries its
// checkout twice after a short wait, and its git fetch/clone the same way; ordinary PR jobs on Linux and macOS do not
// carry the retry steps.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const WORKFLOWS = join(ROOT, ".github", "workflows");
const files = readdirSync(WORKFLOWS).filter((f) => f.endsWith(".yml")).sort();

function jobsOf(text) {
    const lines = text.split("\n");
    const jobsIdx = lines.findIndex((l) => /^jobs:\s*$/.test(l));
    if (jobsIdx < 0) return [];
    const starts = [];
    for (let i = jobsIdx + 1; i < lines.length; i++) {
        if (/^  [A-Za-z0-9_-]+:\s*$/.test(lines[i])) starts.push(i);
        else if (/^\S/.test(lines[i]) && lines[i].trim() !== "") break;
    }
    starts.push(lines.length);
    return starts.slice(0, -1).map((start, i) => {
        const id = /^  ([A-Za-z0-9_-]+):/.exec(lines[start])[1];
        const jobLines = lines.slice(start, starts[i + 1]);
        return { id, text: jobLines.join("\n"), lines: jobLines };
    });
}

function stepsOf(jobLines) {
    const stepsRel = jobLines.findIndex((l) => /^\s+steps:\s*$/.test(l));
    if (stepsRel < 0) return [];
    let stepIndent = null;
    for (let i = stepsRel + 1; i < jobLines.length; i++) {
        const m = /^(\s*)-\s/.exec(jobLines[i]);
        if (m) {
            stepIndent = m[1].length;
            break;
        }
        if (/^\s*#/.test(jobLines[i]) || /^\s*$/.test(jobLines[i])) continue;
        break;
    }
    if (stepIndent === null) return [];
    const stepPrefix = new RegExp(`^${" ".repeat(stepIndent)}-\\s`);
    const starts = [];
    for (let i = stepsRel + 1; i < jobLines.length; i++) {
        if (stepPrefix.test(jobLines[i])) starts.push(i);
        else if (!/^\s*$/.test(jobLines[i]) && jobLines[i].search(/\S/) < stepIndent) break;
    }
    starts.push(jobLines.length);
    return starts.slice(0, -1).map((start, i) => jobLines.slice(start, starts[i + 1]).join("\n"));
}

const parsed = files.map((file) => {
    const text = readFileSync(join(WORKFLOWS, file), "utf8").replace(/\r\n/g, "\n");
    return { file, text, jobs: jobsOf(text) };
});

// Workflows that build, sign, package or publish a release (or publish an image or channel). Their jobs keep the checkout
// and fetch retries on every OS; ordinary PR jobs on Linux and macOS do not.
const RELEASE_PUBLISH_WORKFLOWS = new Set([
    "build-arch-package.yml",
    "build-linux.yml",
    "build-macos.yml",
    "build-server-package.yml",
    "build-windows.yml",
    "container-image.yml",
    "nightly-release.yml",
    "packaging-preflight.yml",
    "publish-aur.yml",
    "publish-linux-repo.yml",
    "publish-widget-sdk.yml",
    "release-channels.yml",
    "release-core.yml",
    "release-rehearsal.yml",
    "release-retry.yml",
    "release-watch.yml",
]);

function isWindowsJob(job) {
    const runsOn = /^\s+runs-on:\s*(.+)$/m.exec(job.text)?.[1] ?? "";
    const windowsRunner = /windows-latest/.test(runsOn);
    const windowsMatrix = /^\s+runs-on:\s*\$\{\{\s*matrix\.os/m.test(job.text) && /windows-latest/.test(job.text);
    return windowsRunner || windowsMatrix;
}

function isCovered(file, job) {
    return isWindowsJob(job) || RELEASE_PUBLISH_WORKFLOWS.has(file);
}

const windowsJobs = [];
for (const { file, jobs } of parsed) {
    for (const job of jobs) {
        if (isWindowsJob(job)) windowsJobs.push({ file, id: job.id, text: job.text });
    }
}

describe("every workflow job on windows-latest has a timeout-minutes", () => {
    it("finds the Windows jobs across the workflows", () => {
        expect(windowsJobs.length).toBeGreaterThanOrEqual(20);
        expect(windowsJobs.map((j) => `${j.file}:${j.id}`)).toEqual(
            expect.arrayContaining([
                "build-server-package.yml:sign-windows",
                "build-windows.yml:build",
                "build-windows.yml:sign",
                "ci-nightly-build.yml:build-and-test",
                "ci-pr.yml:rust",
                "ci-pr.yml:rust-windows-build",
                "ci-pr.yml:cef-windows",
                "ci-pr.yml:docs-index",
                "release-core.yml:suite",
                "release-core.yml:check-signed-windows",
                "release-core.yml:winget",
                "release-core.yml:ms-store",
                "typing-stress.yml:stress",
                "windows-service-check.yml:service",
            ]),
        );
    });

    it.each(windowsJobs.map((j) => [`${j.file}:${j.id}`, j]))("%s has a timeout-minutes", (_name, job) => {
        expect(job.text, `${job.file}:${job.id}`).toMatch(/^\s+timeout-minutes:\s*\S+/m);
    });
});

describe("checkout and git fetch/clone retries are scoped to Windows and release/publish jobs", () => {
    it("wraps each checkout in two waits, a retry and a final attempt", () => {
        const failures = [];
        for (const { file, jobs } of parsed) {
            for (const job of jobs) {
                const steps = stepsOf(job.lines);
                const covered = isCovered(file, job);
                if (!covered) {
                    for (const step of steps) {
                        if (/^\s+id:\s*retry_/m.test(step) || /^Wait before/.test(/^\s*- name:\s*(.*)$/m.exec(step)?.[1] ?? "")) {
                            failures.push(`${file}:${job.id}: retry step outside Windows/release-publish scope`);
                        }
                    }
                    continue;
                }
                for (let i = 0; i < steps.length; i++) {
                    const step = steps[i];
                    if (!/uses:\s*actions\/checkout@/.test(step)) continue;
                    const id = /^\s+id:\s*(\S+)/m.exec(step)?.[1] ?? "";
                    const isFirst = Boolean(id) && !id.startsWith("retry_") && /^\s+continue-on-error:\s*true/m.test(step);
                    if (!isFirst) {
                        failures.push(`${file}:${job.id} step ${i + 1}: checkout is not the first attempt of a retry group`);
                        continue;
                    }
                    const wait1 = steps[i + 1] ?? "";
                    const retry = steps[i + 2] ?? "";
                    const wait2 = steps[i + 3] ?? "";
                    const final = steps[i + 4] ?? "";
                    const retryId = `retry_${id}`;
                    if (!(/^\s+run:\s*sleep 60$/m.test(wait1) && wait1.includes(`steps.${id}.outcome == 'failure'`))) {
                        failures.push(`${file}:${job.id} after checkout ${id}: no wait step`);
                    }
                    if (!(
                        /uses:\s*actions\/checkout@/.test(retry) &&
                        retry.includes(`id: ${retryId}`) &&
                        /^\s+continue-on-error:\s*true/m.test(retry) &&
                        retry.includes(`steps.${id}.outcome == 'failure'`)
                    )) {
                        failures.push(`${file}:${job.id} after checkout ${id}: no retry checkout`);
                    }
                    if (!(/^\s+run:\s*sleep 60$/m.test(wait2) && wait2.includes(`steps.${retryId}.outcome == 'failure'`))) {
                        failures.push(`${file}:${job.id} after checkout ${id}: no final wait step`);
                    }
                    if (!(/uses:\s*actions\/checkout@/.test(final) && final.includes(`steps.${retryId}.outcome == 'failure'`))) {
                        failures.push(`${file}:${job.id} after checkout ${id}: no final checkout attempt`);
                    }
                    i += 4;
                }
            }
        }
        expect(failures).toEqual([]);
    });

    it("retries git fetch and git clone only in the covered jobs", () => {
        const failures = [];
        for (const { file, jobs } of parsed) {
            for (const job of jobs) {
                const covered = isCovered(file, job);
                for (const step of stepsOf(job.lines)) {
                    if (!/\bgit\s+(fetch|clone)\b/.test(step)) continue;
                    if (covered && !/for attempt in 1 2 3/.test(step)) {
                        failures.push(`${file}:${job.id}: ${/git\s+(fetch|clone)\b/.exec(step)[0]} without retry`);
                    }
                    if (!covered && /for attempt in 1 2 3/.test(step)) {
                        failures.push(`${file}:${job.id}: git fetch/clone retry outside Windows/release-publish scope`);
                    }
                }
            }
        }
        expect(failures).toEqual([]);
    });
});
