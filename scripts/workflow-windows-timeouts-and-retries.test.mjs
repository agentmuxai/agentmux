// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A workflow job on windows-latest needs a timeout-minutes so a hung runner ends at about twice the job's normal run
// instead of GitHub's default hour; every job that checks out the repository retries the checkout twice after a short
// wait, so a transient network failure does not fail the job; and a git fetch/clone retries the same way.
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
    // Jobs sit at the indentation of the first key under `jobs:` (2 spaces in most workflows, 4 in some).
    let indent = null;
    for (let i = jobsIdx + 1; i < lines.length; i++) {
        if (/^\s*$/.test(lines[i]) || /^\s*#/.test(lines[i])) continue;
        const m = /^(\s*)[A-Za-z0-9_-]+:\s*$/.exec(lines[i]);
        if (m) indent = m[1].length;
        break;
    }
    if (indent === null) return [];
    const jobKey = new RegExp(`^ {${indent}}([A-Za-z0-9_-]+):\\s*$`);
    const found = [];
    let current = null;
    for (let i = jobsIdx + 1; i < lines.length; i++) {
        const m = jobKey.exec(lines[i]);
        if (m) {
            if (current) current.end = i;
            current = { id: m[1], start: i, end: lines.length };
            found.push(current);
            continue;
        }
        if (current && /^\S/.test(lines[i]) && lines[i].trim() !== "") {
            current.end = i;
            break;
        }
    }
    return found.map(({ id, start, end }) => {
        const jobLines = lines.slice(start, end);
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

describe("every workflow job on windows-latest has a timeout-minutes", () => {
    const windowsJobs = [];
    for (const { file, jobs } of parsed) {
        for (const job of jobs) {
            const runsOn = /^\s+runs-on:\s*(.+)$/m.exec(job.text)?.[1] ?? "";
            const windowsRunner = /windows-latest/.test(runsOn);
            const windowsMatrix = /^\s+runs-on:\s*\$\{\{\s*matrix\.os/m.test(job.text) && /windows-latest/.test(job.text);
            if (windowsRunner || windowsMatrix) windowsJobs.push({ file, id: job.id, text: job.text });
        }
    }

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

describe("every job that checks out the repository retries the checkout", () => {
    it("finds jobs in workflows that indent jobs by four spaces", () => {
        const contract = parsed.find((p) => p.file === "cli-hook-contract.yml");
        expect(contract?.jobs.map((j) => j.id)).toContain("contract");
    });

    it("wraps each checkout in two waits, a retry and a final attempt", () => {
        const failures = [];
        for (const { file, jobs } of parsed) {
            for (const job of jobs) {
                const steps = stepsOf(job.lines);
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
                    const coreFiles = ["ci-pr.yml", "input-handler-guardrails.yml", "ci-nightly-build.yml"];
                    if (coreFiles.includes(file)) {
                        if (!/^\s+timeout-minutes:\s*\d+/m.test(step)) {
                            failures.push(`${file}:${job.id} checkout ${id}: no timeout-minutes`);
                        }
                        if (!/^\s+timeout-minutes:\s*\d+/m.test(retry)) {
                            failures.push(`${file}:${job.id} retry checkout ${retryId}: no timeout-minutes`);
                        }
                        if (!/^\s+timeout-minutes:\s*\d+/m.test(final)) {
                            failures.push(`${file}:${job.id} final checkout: no timeout-minutes`);
                        }
                    }
                    i += 4;
                }
            }
        }
        expect(failures).toEqual([]);
    });

    it("retries git fetch and git clone in the scripts that use them", () => {
        const failures = [];
        for (const { file, jobs } of parsed) {
            for (const job of jobs) {
                for (const step of stepsOf(job.lines)) {
                    if (!/\bgit\s+(fetch|clone)\b/.test(step)) continue;
                    if (!/for attempt in 1 2 3/.test(step)) failures.push(`${file}:${job.id}: ${/git\s+(fetch|clone)\b/.exec(step)[0]} without retry`);
                }
            }
        }
        expect(failures).toEqual([]);
    });

    it("bounds checkout steps to 3 minutes and gives jobs room for two retries plus waits", () => {
        const coreFiles = ["ci-pr.yml", "input-handler-guardrails.yml", "ci-nightly-build.yml"];
        const failures = [];
        for (const { file, jobs } of parsed) {
            if (!coreFiles.includes(file)) continue;
            for (const job of jobs) {
                const steps = stepsOf(job.lines);
                const checkoutSteps = steps.filter((s) => /uses:\s*actions\/checkout@/.test(s));
                if (checkoutSteps.length === 0) continue;

                // Each checkout step must have timeout-minutes: 3
                for (let i = 0; i < steps.length; i++) {
                    const step = steps[i];
                    if (!/uses:\s*actions\/checkout@/.test(step)) continue;
                    const toMatch = /^\s+timeout-minutes:\s*(\d+)/m.exec(step);
                    if (!toMatch) {
                        failures.push(`${file}:${job.id} step ${i + 1}: checkout has no timeout-minutes`);
                    } else if (Number(toMatch[1]) !== 3) {
                        failures.push(`${file}:${job.id} step ${i + 1}: checkout timeout-minutes is ${toMatch[1]}, expected 3`);
                    }
                }

                // Job-level timeout must exceed two checkout timeouts (2 * 3 = 6 min) plus two 60s waits (2 min)
                const stepsRel = job.lines.findIndex((l) => /^\s+steps:\s*$/.test(l));
                const header = (stepsRel >= 0 ? job.lines.slice(0, stepsRel) : job.lines).join("\n");
                const jobTimeoutMatch = /^\s+timeout-minutes:\s*(\S+)/m.exec(header);
                if (!jobTimeoutMatch) {
                    failures.push(`${file}:${job.id}: job has no timeout-minutes`);
                    continue;
                }
                const jobTimeoutVal = jobTimeoutMatch[1];
                const jobTimeoutNum = /^\d+$/.test(jobTimeoutVal) ? Number(jobTimeoutVal) : null;
                // Two checkout limits (2 * 3 = 6 min) plus two 60s waits (2 min) = 8 min.
                // An arbitrary job timeout must be strictly greater than 8 min.
                // In addition, short jobs need at least 15 min, docs at least 20 min, rust-windows-host at least 20 min.
                if (jobTimeoutNum !== null) {
                    if (jobTimeoutNum <= 8) {
                        failures.push(`${file}:${job.id}: job timeout-minutes (${jobTimeoutNum}) must be greater than two checkout timeouts plus waits (8 min)`);
                    }
                    if (job.id === "docs" && jobTimeoutNum < 20) {
                        failures.push(`${file}:${job.id}: docs job timeout-minutes (${jobTimeoutNum}) must be at least 20 min to allow 2 retries and 3.4 min run`);
                    }
                    if (job.id === "rust-windows-host" && jobTimeoutNum < 20) {
                        failures.push(`${file}:${job.id}: rust-windows-host timeout-minutes (${jobTimeoutNum}) must be at least 20 min to allow 2 retries and 5.2 min run`);
                    }
                    if (["changes", "ci-required", "docs-index", "main-status", "layout-reads", "sync-ipc", "gates", "doc-link-report", "nightly-status"].includes(job.id) && jobTimeoutNum < 15) {
                        failures.push(`${file}:${job.id}: job timeout-minutes (${jobTimeoutNum}) must be at least 15 min`);
                    }
                }
            }
        }
        expect(failures).toEqual([]);
    });
});
