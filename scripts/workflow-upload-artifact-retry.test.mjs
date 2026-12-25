// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A failed actions/upload-artifact (for example "Failed to FinalizeArtifact") must not turn a passing job red.
// Artifacts a later job needs are uploaded again once, after a short pause, with the same name and overwrite: true;
// the first attempt is continue-on-error: true and the retry is gated on that step's own failure outcome. Diagnostic
// artifacts (logs and reports nothing downloads in CI) are continue-on-error: true instead. A real test or build
// failure still fails the job.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const WORKFLOWS = join(ROOT, ".github", "workflows");
const files = readdirSync(WORKFLOWS).filter((f) => f.endsWith(".yml")).sort();

const DIAGNOSTIC_UPLOADS = new Map([
    ["build-server-package.yml", /^server-package-trace-/],
    ["ci-nightly-build.yml", /^doc-link-report$/],
    ["ci-pr.yml", /^(ci-resource-trace-|landing-demo-tour-report$)/],
    ["developer-image-smoke.yml", /^developer-image-smoke$/],
    ["docs-stale-sweep.yml", /^docs-stale-sweep$/],
    ["memory-soak.yml", /^memory-soak-/],
    ["perf-regression.yml", /^perf-regression-/],
    ["release-core.yml", /^(suite-resource-trace-|upgrade-rehearsal-log$|upgrade-rehearsal-windows-log$|upgrade-rehearsal-macos-log$)/],
    ["headless-upgrade-check.yml", /^upgrade-rehearsal(-windows|-macos)?-log$/],
    ["tmux-tests.yml", /^tmux-resource-trace-/],
    ["typing-stress.yml", /^typing-stress-/],
    ["weekly-web-links.yml", /^web-link-report$/],
]);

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

const isUpload = (step) => /uses:\s*actions\/upload-artifact@/.test(step);
const usesAction = (step) => /uses:\s*(actions\/upload-artifact@[^\s#]+)/.exec(step)?.[1] ?? "";
const artifactName = (step) => /^\s+name:\s*(.+?)\s*$/m.exec(step)?.[1]?.replace(/^(['"])(.*)\1$/, "$2") ?? "";
const isDiagnostic = (file, artifact) => DIAGNOSTIC_UPLOADS.get(file)?.test(artifact) ?? false;

describe("actions/upload-artifact failures do not fail a job whose tests passed", () => {
    it("retries artifacts a later job needs once, and lets diagnostics fail without failing the job", () => {
        const failures = [];
        let uploads = 0;
        let retries = 0;
        let diagnostics = 0;
        for (const file of files) {
            const text = readFileSync(join(WORKFLOWS, file), "utf8").replace(/\r\n/g, "\n");
            for (const job of jobsOf(text)) {
                const steps = stepsOf(job.lines);
                for (let i = 0; i < steps.length; i++) {
                    const step = steps[i];
                    if (!isUpload(step)) continue;
                    uploads++;
                    const artifact = artifactName(step);
                    if (!artifact) {
                        failures.push(`${file}:${job.id} step ${i + 1}: upload has no artifact name`);
                        continue;
                    }
                    if (isDiagnostic(file, artifact)) {
                        diagnostics++;
                        if (!/^\s+continue-on-error:\s*true$/m.test(step)) {
                            failures.push(`${file}:${job.id}: diagnostic upload ${artifact} is not continue-on-error: true`);
                        }
                        if (/^\s+id:\s*upload_/m.test(step) || /^\s+overwrite:\s*true$/m.test(step)) {
                            failures.push(`${file}:${job.id}: diagnostic upload ${artifact} should not carry the retry wrapper`);
                        }
                        continue;
                    }
                    const id = /^\s+id:\s*(\S+)\s*$/m.exec(step)?.[1] ?? "";
                    if (!id.startsWith("upload_")) {
                        failures.push(`${file}:${job.id}: upload ${artifact} has no upload_* id`);
                        continue;
                    }
                    if (!/^\s+continue-on-error:\s*true$/m.test(step)) {
                        failures.push(`${file}:${job.id}: first upload of ${artifact} is not continue-on-error: true`);
                    }
                    const wait = steps[i + 1] ?? "";
                    const retry = steps[i + 2] ?? "";
                    if (!(
                        new RegExp(`^\\s+if:\\s*steps\\.${id}\\.outcome == 'failure'\\s*$`, "m").test(wait) &&
                        /^\s+shell:\s*bash\s*$/m.test(wait) &&
                        /^\s+run:\s*sleep \d+\s*$/m.test(wait)
                    )) {
                        failures.push(`${file}:${job.id}: no pause step scoped to ${id}.outcome before retrying ${artifact}`);
                    }
                    if (!(
                        isUpload(retry) &&
                        usesAction(retry) === usesAction(step) &&
                        artifactName(retry) === artifact &&
                        /^\s+if:\s*steps\.\w+\.outcome == 'failure'\s*$/m.test(retry) &&
                        /^\s+overwrite:\s*true\s*$/m.test(retry)
                    )) {
                        failures.push(`${file}:${job.id}: retry of ${artifact} must upload the same name with overwrite: true, gated on ${id}.outcome`);
                    }
                    if (/^\s+continue-on-error:\s*true$/m.test(retry)) {
                        failures.push(`${file}:${job.id}: retry of ${artifact} must be allowed to fail the job`);
                    }
                    const retryId = /^\s+if:\s*steps\.(\w+)\.outcome == 'failure'\s*$/m.exec(retry)?.[1];
                    if (retryId !== id) {
                        failures.push(`${file}:${job.id}: retry of ${artifact} is gated on ${retryId ?? "?"}, not ${id}`);
                    }
                    retries++;
                    i += 2;
                }
            }
        }
        expect(failures).toEqual([]);
        expect(uploads).toBeGreaterThanOrEqual(40);
        expect(retries).toBeGreaterThanOrEqual(30);
        expect(diagnostics).toBeGreaterThanOrEqual(8);
    });
});
