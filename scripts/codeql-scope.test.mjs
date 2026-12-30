// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The code scanning scope (.github/codeql/codeql-config.yml) leaves out tests and developer-only tooling and nothing
// that ships. This reads the ignore list and checks both sides with example paths.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const config = readFileSync(join(ROOT, ".github/codeql/codeql-config.yml"), "utf8").replace(/\r\n/g, "\n");

const patterns = config
    .split("\n")
    .map((l) => l.match(/^\s+- "(.+)"\s*$/)?.[1])
    .filter(Boolean);

/** A path glob as code scanning reads it: `**` crosses folders, `*` does not. */
function globToRegExp(glob) {
    const body = glob
        .replace(/[.+^${}()|[\]\\]/g, "\\$&")
        .replace(/\*\*\//g, "\u0001")
        .replace(/\*\*/g, "\u0002")
        .replace(/\*/g, "[^/]*")
        .replace(/\u0001/g, "(?:.*/)?")
        .replace(/\u0002/g, ".*");
    return new RegExp(`^${body}$`);
}
const ignored = (path) => patterns.some((p) => globToRegExp(p).test(path));

describe("code scanning scope", () => {
    it("reads the ignore list", () => {
        expect(patterns.length).toBeGreaterThan(10);
    });

    it("leaves out tests, fixtures and developer-only harnesses", () => {
        for (const path of [
            "crates/srv/src/server/remote_ops/tests.rs",
            "crates/srv-core/src/backend/vault/changes_tests.rs",
            "crates/srv-core/src/backend/storage/filestore/tests_deltas.rs",
            "crates/mcp/src/tests/terminal_tests.rs",
            "frontend/app/view/agent/memory-reinjection.test.ts",
            "scripts/perf/type-into-pane.mjs",
            "scripts/ui-screenshots/lib/session.mjs",
            "scripts/verify-shortcuts-l3-linux.mjs",
            "scripts/linux-upgrade-harness/mirror/mirror.py",
            "scripts/net-fault/proxy.mjs",
            "docs/specs/SPEC_X.md",
        ]) {
            expect(ignored(path), path).toBe(true);
        }
    });

    it("keeps what ships and what builds it in scope", () => {
        for (const path of [
            "crates/srv/src/server/local_session_update.rs",
            "crates/srv-core/src/backend/vault/import/keeper.rs",
            "crates/srv-core/src/backend/shellintegration/muxlog.mjs",
            "crates/launcher/src/ui_liveness.rs",
            "frontend/app/view/agent/components/layout-browser-input.ts",
            ".github/workflows/build-server-package.yml",
            ".github/actions/actions-broker/broker.py",
            "scripts/package-server.sh",
            "scripts/gen-ipc-catalog.mjs",
            "scripts/release-gate.mjs",
        ]) {
            expect(ignored(path), path).toBe(false);
        }
    });
});

describe("code scanning workflow", () => {
    const workflow = readFileSync(join(ROOT, ".github/workflows/codeql.yml"), "utf8").replace(/\r\n/g, "\n");
    const on = workflow.slice(workflow.indexOf("\non:"), workflow.indexOf("\nconcurrency:"));

    it("runs on every pull request to main, with no path filter, so a result always exists", () => {
        expect(on).toMatch(/\n {2}pull_request:\n {4}branches: \[main\]\n/);
        expect(on).not.toMatch(/\bpaths(-ignore)?:/);
    });

    it("runs in the merge queue and on main", () => {
        expect(on).toMatch(/\n {2}merge_group:\n {4}types: \[checks_requested\]\n/);
        expect(on).toMatch(/\n {2}push:\n {4}branches: \[main\]\n/);
    });

    const steps = workflow.slice(workflow.indexOf("\n    steps:")).split(/\n {6}- name: /).slice(1);
    const step = (name) => steps.find((s) => s.startsWith(`${name}\n`)) ?? "";

    it("skips the Rust checkout and analysis in the merge queue", () => {
        const codeqlSteps = steps.filter((s) => /uses: (actions\/checkout|github\/codeql-action\/(init|analyze))/.test(s));
        expect(codeqlSteps).toHaveLength(5);
        for (const step of codeqlSteps) {
            expect(step).toContain("github.event_name != 'merge_group' || matrix.language != 'rust'");
        }
        // The checkout retries wait only after a failed attempt, which cannot happen when the checkout was skipped.
        expect(steps.filter((step) => /run: sleep 60/.test(step))).toHaveLength(2);
    });

    it("takes main's Rust result only for a pull request the classifier says changes no Rust", () => {
        expect(step("Find whether the pull request changes Rust")).toContain(
            "if: github.event_name == 'pull_request' && matrix.language == 'rust'"
        );
        expect(step("Find whether the pull request changes Rust")).toContain("node scripts/ci-classify-changes.mjs");
        expect(step("Fetch main's Rust scan result")).toContain(
            "if: steps.changes.outcome == 'success' && steps.changes.outputs.rust == 'false'"
        );
        expect(step("Upload main's Rust result for this pull request")).toContain(
            "if: steps.main_result.outcome == 'success'"
        );
    });

    it("scans whenever main's result was not uploaded", () => {
        for (const name of ["Initialize CodeQL", "Analyze"]) {
            expect(step(name)).toContain("&& steps.reuse.outcome != 'success'");
        }
        // Each of the three may fail without failing the job, so the scan can still run.
        for (const name of [
            "Find whether the pull request changes Rust",
            "Fetch main's Rust scan result",
            "Upload main's Rust result for this pull request",
        ]) {
            expect(step(name)).toContain("continue-on-error: true");
        }
        // A failed upload leaves the action's "category already used" mark, which would fail the scan's own upload.
        expect(step("Clear the failed upload's mark, so the scan can upload")).toContain("if: steps.reuse.outcome == 'failure'");
    });
});
