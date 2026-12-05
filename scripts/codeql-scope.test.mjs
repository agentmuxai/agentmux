// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The code scanning scope (.github/codeql/codeql-config.yml) leaves out tests and developer-only tooling and nothing
// that ships. This reads the ignore list and checks both sides with example paths.
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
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

    const steps = workflow.slice(workflow.indexOf("\n    steps:")).split(/\n {6}- (?=id:|name:)/).slice(1);
    const scope = steps.find((step) => step.startsWith("id: scope"));
    const analysis = steps.filter((step) => !step.startsWith("id: scope"));

    it("skips the Rust analysis in the merge queue, or when the pull request changes no Rust, in every step", () => {
        expect(analysis).toHaveLength(3);
        for (const step of analysis) {
            expect(step).toContain(
                "if: (github.event_name != 'merge_group' || matrix.language != 'rust') && steps.scope.outputs.skip != 'true'",
            );
        }
    });

    it("decides the scope for the Rust leg of a pull request only, so push, schedule and dispatch always analyse Rust", () => {
        expect(scope).toContain("if: github.event_name == 'pull_request' && matrix.language == 'rust'");
        expect(workflow).toMatch(/\n {6}pull-requests: read/);
    });

    it("reads the changed files from the API for the event's pull request number, not from the tree", () => {
        expect(scope).toContain("PR: ${{ github.event.pull_request.number }}");
        expect(scope).toContain('gh api --paginate "repos/$REPO/pulls/$PR/files"');
        expect(scope).not.toMatch(/git (diff|ls-files|log)/);
        expect(analysis[0]).toContain("actions/checkout");
        expect(workflow.indexOf("id: scope")).toBeLessThan(workflow.indexOf("actions/checkout"));
    });

    /** Runs the scope step's script with a stand-in `gh` that prints `files` (or fails) and returns its `skip` output. */
    function skipFor({ files, fail = false }) {
        const dir = mkdtempSync(join(tmpdir(), "scope-"));
        const out = join(dir, "out");
        writeFileSync(out, "");
        const gh = join(dir, "gh");
        writeFileSync(gh, fail ? "#!/bin/sh\nexit 1\n" : `#!/bin/sh\ncat <<'LIST'\n${files.join("\n")}\nLIST\n`);
        chmodSync(gh, 0o755);
        const script = scope.slice(scope.indexOf("        run: |\n") + "        run: |\n".length).split("\n\n")[0];
        const run = spawnSync("bash", ["-c", script.split("\n").map((l) => l.slice(10)).join("\n")], {
            env: { PATH: `${dir}:${process.env.PATH}`, REPO: "o/r", PR: "1", GITHUB_OUTPUT: out },
            encoding: "utf8",
        });
        expect(run.status, run.stderr).toBe(0);
        return readFileSync(out, "utf8").trim();
    }

    it("skips Rust for a pull request that changes no Rust", () => {
        expect(skipFor({ files: ["frontend/app/window/logo-menu.tsx", "scripts/x.mjs", "docs/specs/SPEC_X.md"] })).toBe("skip=true");
    });

    it("keeps Rust for any file that can change what the Rust analysis reads", () => {
        for (const path of [
            "crates/srv/src/server/x.rs",
            "crates/srv/README.md",
            "Cargo.toml",
            "Cargo.lock",
            "tools/x/Cargo.toml",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            "src/anything.rs",
            ".github/codeql/codeql-config.yml",
            ".github/workflows/codeql.yml",
        ]) {
            expect(skipFor({ files: ["frontend/a.ts", path] }), path).toBe("skip=false");
        }
    });

    it("keeps Rust when the API fails, answers nothing or lists 3000 files", () => {
        expect(skipFor({ files: [], fail: true })).toBe("skip=false");
        expect(skipFor({ files: [""] })).toBe("skip=false");
        expect(skipFor({ files: Array.from({ length: 3000 }, (_, i) => `frontend/f${i}.ts`) })).toBe("skip=false");
    });
});
