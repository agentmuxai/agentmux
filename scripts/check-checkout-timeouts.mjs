#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-checkout-timeouts.mjs: checks that checkout steps (especially those with continue-on-error)
// and jobs in core CI workflows (.github/workflows/ci-pr.yml, input-handler-guardrails.yml,
// ci-nightly-build.yml) have timeout-minutes configured, preventing hung runner checkouts
// from blocking PRs and the merge queue.
//
//   node scripts/check-checkout-timeouts.mjs

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { isMain } from "./lib/is-main.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const WORKFLOWS = join(ROOT, ".github", "workflows");

export const TARGET_WORKFLOWS = [
    "ci-pr.yml",
    "input-handler-guardrails.yml",
    "ci-nightly-build.yml",
];

export function jobsOf(text) {
    const lines = text.replace(/\r\n/g, "\n").split("\n");
    const jobsIdx = lines.findIndex((l) => /^jobs:\s*$/.test(l));
    if (jobsIdx < 0) return [];
    let indent = null;
    for (let i = jobsIdx + 1; i < lines.length; i++) {
        if (/^\s*$/.test(lines[i]) || /^\s*#/.test(lines[i])) continue;
        const m = /^(\s*)[A-Za-z0-9_-]+:\s*$/.exec(lines[i]);
        if (m) {
            indent = m[1].length;
            break;
        }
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

export function stepsOf(jobLines) {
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

export function findCheckoutTimeoutProblems(filesMap) {
    const problems = [];
    for (const [file, content] of Object.entries(filesMap)) {
        const jobs = jobsOf(content);
        for (const job of jobs) {
            // Check job-level timeout-minutes (must be at the job level, before steps:)
            const stepsIdx = job.lines.findIndex((l) => /^\s+steps:\s*$/.test(l));
            const headerLines = stepsIdx >= 0 ? job.lines.slice(0, stepsIdx) : job.lines;
            const hasJobTimeout = headerLines.some((l) => /^\s+timeout-minutes:\s*\S+/.test(l));
            if (!hasJobTimeout) {
                problems.push(`${file}:${job.id}: job has no timeout-minutes`);
            }

            // Check each step for actions/checkout
            const steps = stepsOf(job.lines);
            for (let i = 0; i < steps.length; i++) {
                const step = steps[i];
                if (!/uses:\s*actions\/checkout@/.test(step)) continue;
                const nameMatch = /^\s*(?:-\s*)?name:\s*(.+)$/m.exec(step);
                const idMatch = /^\s*(?:-\s*)?id:\s*(\S+)/m.exec(step);
                const desc = idMatch ? `id: ${idMatch[1]}` : (nameMatch ? `"${nameMatch[1]}"` : `step ${i + 1}`);
                const hasStepTimeout = /^\s+timeout-minutes:\s*\d+/m.test(step);
                if (!hasStepTimeout) {
                    problems.push(`${file}:${job.id} (${desc}): checkout step has no timeout-minutes`);
                }
            }
        }
    }
    return problems;
}

export function readTargetWorkflows(workflowsDir = WORKFLOWS) {
    const map = {};
    for (const file of TARGET_WORKFLOWS) {
        map[file] = readFileSync(join(workflowsDir, file), "utf8");
    }
    return map;
}

function main() {
    const filesMap = readTargetWorkflows();
    const problems = findCheckoutTimeoutProblems(filesMap);
    if (problems.length > 0) {
        console.error(`check-checkout-timeouts: found ${problems.length} problem(s):`);
        for (const p of problems) {
            console.error(`  - ${p}`);
        }
        process.exit(1);
    }
    console.log("check-checkout-timeouts: all checkout steps and jobs have timeout-minutes.");
}

if (isMain(import.meta.url)) {
    main();
}
