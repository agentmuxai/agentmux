#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Decide which CI jobs a PR's changed files actually require.
 *
 * Implements docs/specs/SPEC_CI_PATH_CONDITIONAL_CHECKS_2026_09_21.md.
 *
 * This is safety-critical in a way that is easy to miss. A job skipped by an
 * `if:` conditional reports "skipped", and GitHub counts skipped as PASSING
 * for a required status check. So a wrong answer here does not fail loudly —
 * it puts a green check on code nobody compiled. Every rule below biases
 * toward running:
 *
 *   R1  "ALL files are docs", never "ANY file is a doc". One source file in an
 *       otherwise-documentation PR must run everything.
 *   R2  Anything unrecognised, malformed or empty means RUN. The worst
 *       outcome allowed is a wasted six minutes.
 *   R3  CI configuration is never documentation — a PR editing the test setup
 *       must not be able to skip the tests it edits.
 *
 *   R8  A PR whose changed files are all documentation or under frontend/ and
 *       outside what the Rust crates read from it needs the frontend legs
 *       but none of the Rust ones (rust=false, frontend=true). The Rust side
 *       reads exactly the paths in RUST_READS_FRONTEND; a test lists every
 *       frontend path the crates name, so a new read cannot go unlisted. The
 *       merge queue applies the same rule to each entry's own diff against the
 *       entry ahead of it (classifyQueueEntry, `--queue`) and takes only `rust`
 *       from it; the rest of what the queue runs is set by ci-pr.yml. A README.md under scripts/ counts with the
 *       frontend files here: no crate and no Rust-job step reads one. An entry of unread text only (isTextOnlyPath) needs
 *       no vitest, build or Rust job in the queue (`frontend=false` as well); a pull request still runs what it did.
 *
 *   R7  A PR that only moves the release version (a release PR) needs none
 *       of the build jobs: every changed file is documentation or a version
 *       manifest, and every changed manifest line is that one version moving
 *       from A to B. Proven from the diff itself, never from a path or a
 *       title, so a "release" PR that also bumps a dependency runs everything.
 *       The frontend legs still run (frontend=true, without the production
 *       build): a test can depend on the version number, and the merge queue
 *       runs them with the new one, so without this it failed there first.
 *
 *   R12 A documentation file a Rust test reads (RUST_READS_DOCS: the app API manifest and the redaction vectors)
 *       is not documentation-only: a change to it runs the Rust legs, in a PR and in the merge queue.
 *
 *   R9  The production frontend build (a step of the frontend job) runs unless
 *       every changed file is documentation or one of BUILD_NEVER_READS: the
 *       Rust sources and their manifests. A file the list does not name runs it.
 *
 *   R14 The machine-checked proofs run when a file they are about changes
 *       (PROOF_INPUTS), in a PR and in the merge queue, and block through
 *       `CI required`. A list that can't be read runs them (R2).
 *
 * Usage:
 *   ci-classify-changes.mjs            # newline-separated paths on stdin
 *   ci-classify-changes.mjs a.md b.rs  # or as arguments (comment-hygiene: allow)
 *   ci-classify-changes.mjs --queue    # a merge queue entry: paths on stdin, prints rust=, frontend=, cef= and proofs=
 *   ... | ci-classify-changes.mjs      # or a JSON array of {filename, patch}
 *                                      # (the PR files API), which R7 needs
 *
 * Prints `key=value` lines suitable for $GITHUB_OUTPUT:
 *   rust=true|false          run the Rust compile/test job
 *   frontend=true|false      run vitest / tsc
 *   frontend_build=true|false  run the production frontend build (R9)
 *   docs_only=true|false     every changed file was documentation
 *   docs_index=true|false    run the specs-index generator on all three OSes
 *   cef=true|false           run the agentmux-cef PR checks: tests on Linux and compile check on Windows (R10)
 *   look=true|false          run Browser watch and eval against the real browser engine (R13)
 *   srv=true|false           run the srv binary's tests in one process on Linux (R12)
 *   deps=true|false          run the known-vulnerability check (R11)
 *   proofs=true|false        run the machine-checked proofs (R14)
 *   version_only=true|false  the PR only moves the release version (R7)
 *
 *   R11 The known-vulnerability check (ci-pr.yml's `advisories`) runs on a PR only when a changed file is a
 *       lock file, a manifest or part of the check itself (DEPENDENCY_INPUTS), and, like every output here, on
 *       anything unrecognised (R2). The nightly and the push to main never depend on this output.
 *
 *   R12 The srv binary's tests also run in ONE process on a PR (ci-pr.yml's `srv tests in one process` step) only when a
 *       changed file is one of the two srv crates or the step's own files (SRV_SINGLE_PROCESS_INPUTS), and, like every
 *       output here, on anything unrecognised (R2). The nightly runs every test in one process; PR CI runs one process per
 *       test, so a test that only passes in a fresh process shows on the PR, not four nights later.
 *
 *   R10 The agentmux-cef crate's PR checks (its tests on Linux in `cef-crate`, its Windows compile check in
 *       `cef-windows`) run only when a changed file is one the crate is built from (CEF_BUILT_FROM), and, like
 *       every output here, on anything unrecognised (R2). The Windows compile check blocks through `CI required`;
 *       the Linux tests report and block nothing until they have been stable for a few days.
 *
 *   R13 Browser watch and eval run against the real browser engine (ci-pr.yml's `browser-look`) only when a changed file
 *       is the CEF runtime's pin, the cef crate's version or the code they are made of (LOOK_INPUTS), and, like every
 *       output here, on anything unrecognised (R2). It blocks through `CI required`: a runtime that lets a reading
 *       script change something must not merge. The merge queue leaves it to the PR's own run.
 */

import { isMain } from "./lib/is-main.mjs";

/**
 * Paths that can change what scripts/gen-docs-index.mjs produces on some OS, or
 * how its cross-platform job runs. Its output is a pure function of file bytes,
 * so it can only start to differ between platforms when the generator, its
 * tests, their runtime (Node/vitest config and dependencies) or the job itself
 * changes — not when a spec does. Specs are still asserted on every PR by the
 * Linux `docs` job. docs/specs/SPEC_DOCS_INDEX_GENERATOR_NODE_PORT_2026_09_23.md §7.
 */
const DOCS_INDEX_PATTERNS = [
    /^scripts\/gen-docs-index\./,
    /^scripts\/test-fixtures\/gen-docs-index\//,
    /^scripts\/ci-classify-changes\./,
    // Its CLI-free tests run in this job's step (ci-pr.yml).
    /^scripts\/cli-probe\//,
    // The other tests that step runs, and what they import (scripts/lib is shared by them). A test of ci-classify-changes
    // reads the step's list and fails when a file it covers is missing here: the job runs on Windows, and a failure
    // only there must show on the PR, not on main.
    /^scripts\/(check-rust-pin|check-shared-paths|check-data-dir|check-test-support-off|check-release-binary-strings|release-gate|release-subject-patterns|release-manifest|release-publish-needs|release-sshsig|ci-main-stalled|ci-main-range|branch-changes|preflight|check-locale-order|check-no-swarm-strings)\./,
    /^scripts\/lib\//,
    /^scripts\/test-release\//,
    // Read by release-subject-patterns.test.mjs: the tag detector's pattern and the stable-build guard's.
    /^scripts\/guard-stable-build\.sh$/,
    /^\.github\/workflows\/nightly-release\.yml$/,
    /^\.github\/workflows\/ci-pr\.yml$/,
    /^package(-lock)?\.json$/,
    /^(vite|vitest)\.config\./,
    // Attributes decide the bytes a checkout gives the generator (eol, text),
    // so changing them can make a committed INDEX.md unreproducible on some OS
    // with no spec or generator touched (Codex P2, #3590).
    /^\.gitattributes$/,
];

/**
 * Paths that cannot affect a build. Deliberately short: every entry here is a
 * promise that no compiler, bundler or test runner reads this file.
 *
 * `docs/**` is safe to list because the `docs` job always runs regardless of
 * this classification — documentation still gets its own gates.
 */
const DOCS_ONLY_PATTERNS = [
    /^docs\/.*$/,
    /^\.changesets\/.*$/,
    /\.mdx?$/i,
    /^LICENSE$/,
    /^NOTICE$/,
    /^CODE_OF_CONDUCT(\.[a-z]+)?$/i,
    /^CONTRIBUTING(\.[a-z]+)?$/i,
];

/**
 * R8. The files under frontend/ that the Rust crates or the Rust job's own steps read, so a change to one of them
 * must run the Rust legs: the ts-rs output and the schemas the srv tests regenerate and compare
 * (frontend/types/rpc/), the key table cef includes at build time, the manifest a srv test checks, and the widget
 * singleton file another srv test reads, the layout vectors a third reads, the text a new widgets.json starts with, which a
 * fourth parses, the list of drop splits srv includes at build time, and the card-repository names a kanban
 * test reads. scripts/ci-classify-changes.test.mjs scans the crates for paths of frontend/ and fails when one is not listed here.
 */
const RUST_READS_FRONTEND = [
    /^frontend\/types\/rpc\//,
    /^frontend\/app\/keybindings\/host-keys\.json$/,
    /^frontend\/app\/store\/rpc-api\//,
    /^frontend\/app\/store\/widget-singleton\.ts$/,
    /^frontend\/app\/view\/agent\/providers\/catalog\.ts$/,
    /^frontend\/layout\/tests\/fixtures\//,
    /^frontend\/app\/util\/widgets-json-template\.jsonc$/,
    /^frontend\/app\/store\/low-disk-levels\.json$/,
    /^frontend\/layout\/lib\/drop-splits\.json$/,
    /^frontend\/app\/view\/drone\/drone-kinds\.generated\.json$/,
    /^frontend\/app\/view\/agent\/defaults\/free-route-models\.json$/,
    /^frontend\/app\/view\/kanban\/repository-names\.json$/,
];

/**
 * R8. A README under scripts/: no crate and no Rust-job step reads one (the test scans the crates). R3 keeps it from
 * being documentation, so the legs that test scripts/ still run.
 */
const SCRIPT_READMES = /^scripts\/(.+\/)?README\.md$/;

/**
 * R8 in the merge queue. The text no test and no build reads, so an entry of it alone has nothing left to run. It lists
 * what is known to be unread, not what looks like text: anything else runs the jobs. So not the pages the frontend job
 * checks (docs/keybindings.md, docs/deep-links.md), not LICENSE or NOTICE (the demo package carries them) and not the
 * READMEs crates compile in under sdk/ and templates/. A README under scripts/ is SCRIPT_READMES, above.
 */
const UNREAD_TEXT = [/^README\.md$/, /^\.changesets\/[^/]+\.md$/, /^docs\/(specs|reports)\/.+\.md$/];

/**
 * R12. The documentation files the Rust tests read at run time (the app API manifest, which three crates check
 * their routes against, and the redaction vectors the frontend shares with the common crate). They are under
 * docs/ but are test inputs, so a change to one is not documentation-only: the Rust legs run (R1, R2). A PR of
 * these alone skipped the Rust job, in a pull request and, since the merge queue applies the same rule to an
 * entry's diff, in the queue; only the push to main ran the tests. scripts/ci-classify-changes.test.mjs scans the
 * crates for a path of docs/ read from the manifest directory and fails when one is not listed here.
 */
const RUST_READS_DOCS = [/^docs\/specs\/app-api-manifest\.json$/, /^docs\/specs\/fixtures\/redaction-vectors\.json$/];

/**
 * R9. What the production frontend build never bundles: the Rust sources and what configures only their build. A
 * PR of these and documentation alone does not pay for the build; anything else does, named here or not (the
 * frontend, the vite and ts configs, the scripts the vite config imports, the npm manifests, schema/, licenses/, a
 * workflow). The one reader of the Rust manifests in a build is the notices plugin's crate list (`cargo metadata`),
 * which the PR check's build leaves out (ci-pr.yml). scripts/ci-classify-changes.test.mjs scans what the build
 * bundles for a path that reaches into crates/.
 */
const BUILD_NEVER_READS = [/^crates\//, /^Cargo\.(toml|lock)$/, /^rust-toolchain(\.toml)?$/, /^\.cargo\//, /^\.config\/nextest\.toml$/];

/**
 * R10. What the agentmux-cef crate's tests are built from, so a change to one of them runs that crate's PR check:
 * the crate, the two workspace crates it depends on by path, the workspace manifests and toolchain pin, the files
 * outside the crate that it includes at compile time (the key table, the settings template, the Linux icon), and
 * the check's own workflow and scripts. scripts/ci-classify-changes.test.mjs scans the crate for such includes and
 * fails when one is not listed here, so a new one cannot go unlisted.
 */
const CEF_BUILT_FROM = [
    /^crates\/(cef|common|procstats)\//,
    /^Cargo\.(toml|lock)$/,
    /^rust-toolchain(\.toml)?$/,
    /^\.cargo\//,
    /^settings-template\.jsonc$/,
    /^assets\/linux\/icons\//,
    // Compiled into the host (vault_confirm/polkit.rs `include_str!`), which the Settings copy command prints.
    /^assets\/linux\/ai\.agentmux\.vault-confirm\.policy$/,
    /^frontend\/app\/keybindings\/host-keys\.json$/,
    /^frontend\/app\/store\/low-disk-levels\.json$/,
    /^\.github\/workflows\/ci-pr\.yml$/,
    /^scripts\/(ci-apt|ci-require-tools|ci-classify-changes)\./,
    /^scripts\/vault-pam-check(\/|\.sh$)/,
];

/**
 * R13. What decides how Browser watch and eval behave: the CEF runtime (its pins and the crate's version), the code of the
 * two, what that code asks of the page, and the check itself.
 */
const LOOK_INPUTS = [
    /^scripts\/cef-build\/cef-runtime-pins\.sh$/,
    /^scripts\/(resolve-cef-runtime|browser-look-check)\.sh$/,
    /^Cargo\.lock$/,
    /^crates\/cef\/Cargo\.toml$/,
    /^crates\/cef\/examples\/look_check\.rs$/,
    /^crates\/cef\/src\/look_check\//,
    /^crates\/cef\/src\/browser_api\/(act|cdp|devtools|drawn|frames|hidden_secrets|page_gate|page_state|read_script|secret|shown_once|snapshot|typed_value|vault_slots|visibility|watch|whole_page)\.rs$/,
    /^crates\/cef\/src\/browser_api\/scripts\/(read_guard|watch\w*)\.js$/,
    // What looks like a secret.
    /^crates\/common\/src\/(redact|secret_shape|shown_once)\.rs$/,
    /^\.github\/workflows\/ci-pr\.yml$/,
    /^scripts\/ci-classify-changes\./,
];

/**
 * R12. What can make a srv test depend on the process it runs in: the two srv crates (the core's tests run in the
 * core's own binary, the server layer's in agentmux-srv's), and the step's own workflow, script and this classifier.
 */
const SRV_SINGLE_PROCESS_INPUTS = [
    /^crates\/srv(-core)?\//,
    /^\.github\/workflows\/ci-pr\.yml$/,
    /^scripts\/(ci-srv-single-process|ci-classify-changes)\./,
];

/**
 * R14. The code the Kani proofs are about (.github/workflows/kani-proofs.yml), and the check itself. Kept by hand: a new proof
 * adds its own file and every file whose functions it runs. scripts/check-kani-run.test.mjs holds the part of that rule a test
 * can see: every file with a proof, and the file it is named after, is here, and every file here exists.
 */
export const PROOF_INPUTS = [
    "crates/srv-core/src/backend/reactive/trust_proofs.rs",
    "crates/srv-core/src/backend/reactive/deliver_steps.rs",
    "crates/srv-core/src/backend/reactive/sanitize.rs",
    "crates/srv-core/src/backend/reactive/types.rs",
    "crates/srv-core/src/backend/reactive/leader_confirm.rs",
    "crates/srv-core/src/backend/reactive/leader_confirm_proofs.rs",
    "crates/srv-core/src/backend/message_origin.rs",
    "crates/srv-core/src/backend/memory/dream_select_proofs.rs",
    "crates/srv-core/src/backend/memory/dream_select.rs",
    "crates/srv-core/src/privacy.rs",
    "scripts/check-kani-run.mjs",
    ".github/workflows/kani-proofs.yml",
];

/**
 * R11. What the known-vulnerability check reads: the Rust and npm lock files and manifests, the ignore lists, the
 * check's own scripts, and the workflow that runs it. A change to one of them runs the check on a PR.
 */
const DEPENDENCY_INPUTS = [
    /^Cargo\.(toml|lock)$/,
    /^crates\/[^/]+\/Cargo\.toml$/,
    /^deny\.toml$/,
    /^package(-lock)?\.json$/,
    /^\.github\/npm-audit-ignore\.json$/,
    /^scripts\/(advisory-ignores|npm-audit-gate)\./,
    /^\.github\/workflows\/ci-pr\.yml$/,
];

/**
 * R3. Checked BEFORE the docs patterns, so a `.md` file under `.github/` (an
 * issue template, a workflow's README) can never be classified as harmless.
 * These directories configure what CI does; a change to them must exercise it.
 */
/**
 * `.changesets/` is deliberately absent — it belongs in DOCS_ONLY_PATTERNS
 * above. A `.changeset/` (singular) entry sat here and was dead code: no such
 * directory exists in this repo (reagentx P2, PR #3491).
 *
 * **Do not "correct the typo" by moving `.changesets/` into this list.** Every
 * PR carries a changeset entry, so classifying them as never-docs would force
 * a full build on every PR and this mechanism would never fire once. Verified
 * 2026-09-21: `.changesets/` is read only by `release.sh`, `package*.sh`,
 * `bump-wrapper.sh`, `dev-local.sh`, `gen-seed.js` and `nightly-release.yml`
 * — none of which run in the PR lane.
 */
const NEVER_DOCS_PREFIXES = [".github/", "scripts/", "tools/"];
const NEVER_DOCS_EXACT = ["Taskfile.yml", "Taskfile.yaml", ".gitattributes", ".gitignore"];

/** Normalize a path the way git reports it, tolerating quoting and `\` separators. */
function normalize(rawPath) {
    let p = String(rawPath ?? "").trim();
    if (p.startsWith('"') && p.endsWith('"') && p.length >= 2) {
        p = p.slice(1, -1);
    }
    return p.replace(/\\/g, "/").replace(/^\.\//, "");
}

/**
 * The files a release bumps (scripts/release.sh via bump-wrapper.sh), each with
 * the shape of its version line. Only these, at the repo root: a crate's own
 * Cargo.toml inherits the workspace version and never changes in a release.
 */
const VERSION_MANIFESTS = {
    "Cargo.toml": /^\s*version\s*=\s*"([^"]+)"\s*$/,
    "Cargo.lock": /^\s*version\s*=\s*"([^"]+)"\s*$/,
    "package.json": /^\s*"version"\s*:\s*"([^"]+)"\s*,?\s*$/,
    "package-lock.json": /^\s*"version"\s*:\s*"([^"]+)"\s*,?\s*$/,
};

/**
 * R7: whether the changed files only move the release version, from their
 * unified-diff patches (the PR files API's `patch`). Requires, all at once:
 *  - every file is documentation (isDocsOnlyPath) or a VERSION_MANIFESTS file;
 *  - package.json is among them (it carries the release version), and every
 *    manifest has a patch (the API omits it for a huge or binary diff);
 *  - every added or removed line of every manifest is a version line;
 *  - every removed version is the same value A and every added one the same
 *    value B, A != B, as many added as removed. A dependency bump has its
 *    own versions (and a lockfile checksum line), so it can't pass.
 * Returns { ok: true, from, to } or { ok: false, reason }.
 */
export function versionOnlyChange(entries) {
    const list = Array.isArray(entries) ? entries : [];
    const manifests = [];
    for (const e of list) {
        const filename = normalize(typeof e === "string" ? e : e?.filename);
        if (filename === "") return { ok: false, reason: "an entry has no file name" };
        if (VERSION_MANIFESTS[filename]) {
            manifests.push({ filename, patch: typeof e === "object" ? e.patch : undefined });
        } else if (!isDocsOnlyPath(filename)) {
            return { ok: false, reason: `${filename} is neither documentation nor a version manifest` };
        }
    }
    if (!manifests.some((m) => m.filename === "package.json")) return { ok: false, reason: "package.json's version doesn't change" };
    const removed = new Set();
    const added = new Set();
    let removedCount = 0;
    let addedCount = 0;
    for (const { filename, patch } of manifests) {
        if (typeof patch !== "string" || patch === "") return { ok: false, reason: `no diff available for ${filename}` };
        for (const line of patch.split(/\r?\n/)) {
            if (line.startsWith("@@") || line === "" || line.startsWith(" ") || line.startsWith("\\")) continue;
            const sign = line[0];
            if (sign !== "+" && sign !== "-") return { ok: false, reason: `unexpected diff line in ${filename}` };
            const m = VERSION_MANIFESTS[filename].exec(line.slice(1));
            if (!m) return { ok: false, reason: `${filename} changes more than its version` };
            if (sign === "-") {
                removed.add(m[1]);
                removedCount++;
            } else {
                added.add(m[1]);
                addedCount++;
            }
        }
    }
    if (removed.size !== 1 || added.size !== 1 || removedCount !== addedCount || removedCount === 0) {
        return { ok: false, reason: "the version lines don't all move from one value to one other" };
    }
    const [from] = removed;
    const [to] = added;
    if (from === to) return { ok: false, reason: "the version doesn't change" };
    // A value Cargo and npm would reject still agrees across the files, and the
    // release consistency check only checks agreement: build it (Codex, #4494).
    for (const v of [from, to]) {
        if (!SEMVER.test(v)) return { ok: false, reason: `"${v}" isn't a valid version` };
    }
    return { ok: true, from, to };
}

/** A semantic version as Cargo and npm accept it: X.Y.Z, optional -pre and +build. */
const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$/;

/** R8: a file under frontend/, or a README under scripts/, that no Rust crate or Rust-job step reads: the frontend legs check it. */
export function isFrontendOnlyPath(rawPath) {
    const p = normalize(rawPath);
    if (SCRIPT_READMES.test(p)) return true;
    return p.startsWith("frontend/") && !RUST_READS_FRONTEND.some((re) => re.test(p));
}

/** A text file nothing reads, so a merge queue entry of such files has nothing left to test (R8). */
export function isTextOnlyPath(rawPath) {
    const p = normalize(rawPath);
    return SCRIPT_READMES.test(p) || UNREAD_TEXT.some((re) => re.test(p));
}

/** R9: a file the production frontend build never bundles. */
export function isRustOnlyPath(rawPath) {
    const p = normalize(rawPath);
    return BUILD_NEVER_READS.some((re) => re.test(p));
}

/** R10: a file the agentmux-cef crate's tests are built from. */
export function isCefInput(rawPath) {
    const p = normalize(rawPath);
    return CEF_BUILT_FROM.some((re) => re.test(p));
}

/** R13: a file that decides how Browser watch and eval behave. */
export function isLookInput(rawPath) {
    const p = normalize(rawPath);
    return LOOK_INPUTS.some((re) => re.test(p));
}

/** R12: a file that can make a srv test depend on the process it runs in. */
export function isSrvSingleProcessInput(rawPath) {
    const p = normalize(rawPath);
    return SRV_SINGLE_PROCESS_INPUTS.some((re) => re.test(p));
}

/** R14: a file the proofs are about. */
export function isProofInput(rawPath) {
    return PROOF_INPUTS.includes(normalize(rawPath));
}

/** R11: a file the known-vulnerability check reads. */
export function isDependencyInput(rawPath) {
    const p = normalize(rawPath);
    return DEPENDENCY_INPUTS.some((re) => re.test(p));
}

/** True when this single path provably cannot affect any build output. */
export function isDocsOnlyPath(rawPath) {
    const p = normalize(rawPath);
    if (p === "") return false; // R2
    if (NEVER_DOCS_EXACT.includes(p)) return false; // R3
    if (NEVER_DOCS_PREFIXES.some((prefix) => p.startsWith(prefix))) return false; // R3
    if (RUST_READS_DOCS.some((re) => re.test(p))) return false; // R12
    return DOCS_ONLY_PATTERNS.some((re) => re.test(p));
}

/**
 * Classify a whole changed-file list.
 *
 * An empty list is NOT treated as "nothing changed, skip everything" — an
 * empty list is far more likely to mean the API call failed or returned
 * something unexpected, so it runs everything (R2).
 */
export function classifyChanges(files) {
    const paths = (Array.isArray(files) ? files : [])
        .map(normalize)
        .filter((p) => p !== "");

    if (paths.length === 0) {
        return {
            rust: true,
            frontend: true,
            frontend_build: true,
            docs_only: false,
            docs_index: true,
            cef: true,
            look: true,
            srv: true,
            deps: true,
            proofs: true,
            reason: "no files resolved — running everything (R2)",
        };
    }

    // R2 for the index job too: an entry that is not a string means the input
    // was not what this script expects, so run it rather than trust the rest.
    const malformed = files.some((f) => typeof f !== "string");
    const docs_index = malformed || paths.some((p) => DOCS_INDEX_PATTERNS.some((re) => re.test(p)));
    // R2 for the agentmux-cef check as well; otherwise only a change to what the crate is built from runs it (R10).
    const cef = malformed || paths.some(isCefInput);
    // R2 for the look check too; otherwise only a change to the CEF runtime or to that code runs it (R13).
    const look = malformed || paths.some(isLookInput);
    // R2 for the srv single-process step too; otherwise only a change to a srv crate or the step's own files runs it (R12).
    const srv = malformed || paths.some(isSrvSingleProcessInput);
    // R2 for the known-vulnerability check too; otherwise only a change to what it reads runs it (R11).
    const deps = malformed || paths.some(isDependencyInput);
    // R2 for the proofs too; otherwise only a change to what they are about runs them (R14).
    const proofs = malformed || paths.some(isProofInput);

    const nonDocs = paths.filter((p) => !isDocsOnlyPath(p));
    if (nonDocs.length === 0) {
        return {
            rust: false,
            frontend: false,
            frontend_build: false,
            docs_only: true,
            docs_index,
            cef,
            look,
            srv,
            deps,
            proofs,
            reason: `all ${paths.length} changed file(s) are documentation`,
        };
    }

    // R8: only the frontend (and documentation) changed, and nothing the Rust side reads.
    if (nonDocs.every(isFrontendOnlyPath)) {
        return {
            rust: false,
            frontend: true,
            frontend_build: true,
            docs_only: false,
            docs_index,
            cef,
            look,
            srv,
            deps,
            proofs,
            reason: `all ${nonDocs.length} non-doc file(s) are frontend files or script READMEs no Rust crate reads, e.g. ${nonDocs[0]} (R8)`,
        };
    }

    // R9: the frontend legs run, and the build with them unless only Rust files (and documentation) changed.
    const built = nonDocs.find((p) => !isRustOnlyPath(p));
    return {
        rust: true,
        frontend: true,
        frontend_build: built !== undefined,
        docs_only: false,
        docs_index,
        cef,
        look,
        srv,
        deps,
        proofs,
        // Naming a concrete file makes a wrong decision debuggable from the log
        // alone, without re-deriving the whole list.
        reason: `${nonDocs.length} non-doc file(s), e.g. ${nonDocs[0]}; frontend build: ${built !== undefined ? `yes, e.g. ${built}` : "no, only Rust files (R9)"}`,
    };
}

/**
 * The merge queue's decision for one entry: whether the Rust job, the frontend legs (vitest and the build), the
 * Windows agentmux-cef compile check and the proofs run.
 * `files` are the paths the entry changes against its own base (the entry ahead of it in the queue, or main), a
 * rename listed under both names. Everything else the queue runs stays as ci-pr.yml's `merge_group` branch sets it.
 * It is the same decision as a PR's (classifyChanges), with R2 made stricter: a list that is empty, or has an entry
 * that is not a non-empty string, runs all of them, where classifyChanges would drop the bad entry and judge the rest.
 */
export function classifyQueueEntry(files) {
    const list = Array.isArray(files) ? files : [];
    if (list.length === 0 || list.some((f) => typeof f !== "string" || normalize(f) === "")) {
        return { rust: true, frontend: true, cef: true, proofs: true, reason: "no usable file list for this queue entry, so the Rust, frontend and agentmux-cef Windows checks and the proofs run (R2)" };
    }
    const r = classifyChanges(list);
    const textOnly = list.every(isTextOnlyPath);
    return { rust: r.rust, frontend: !textOnly, cef: r.cef, proofs: r.proofs, reason: `queue entry: ${textOnly ? `all ${list.length} changed file(s) are text` : r.reason}` };
}

/**
 * Classify the PR files API's entries ({filename, patch, previous_filename}). A version-only PR
 * (R7) skips the build jobs; anything else is classified by its paths exactly
 * as classifyChanges does, and an entry without a string filename is malformed
 * (R2: run everything). A renamed file counts under both of its names: the old
 * path is changed too (a Rust test may still read it), and a rename is never a
 * version-only change.
 */
export function classifyPullFiles(entries) {
    const list = Array.isArray(entries) ? entries : [];
    const names = list.map((e) => (e && typeof e === "object" && typeof e.filename === "string" ? e.filename : null));
    if (list.length === 0 || names.some((n) => n === null)) {
        return { ...classifyChanges([]), version_only: false };
    }
    const moved = list.map((e) => e.previous_filename).filter((p) => p !== undefined && p !== null);
    // A previous name that is not a string is malformed too (R2).
    if (moved.some((p) => typeof p !== "string")) return { ...classifyChanges([]), version_only: false };
    const version = moved.length > 0 ? { ok: false, reason: "a file was renamed" } : versionOnlyChange(list);
    if (version.ok) {
        return {
            rust: false,
            // The tests can depend on the version number: run them before the merge queue does (R7).
            frontend: true,
            frontend_build: false,
            docs_only: false,
            docs_index: false,
            cef: false,
            look: false,
            srv: false,
            // The release moves only the version lines of the lock files: no dependency changes.
            deps: false,
            proofs: false,
            version_only: true,
            reason: `version-only change, ${version.from} -> ${version.to} (R7)`,
        };
    }
    const byPath = classifyChanges([...names, ...moved]);
    return { ...byPath, version_only: false, reason: `${byPath.reason}; not version-only: ${version.reason}` };
}

async function readStdin() {
    if (process.stdin.isTTY) return "";
    let data = "";
    for await (const chunk of process.stdin) data += chunk;
    return data;
}

// Entry point only when executed directly, so the test can import the pure
// functions above without this running.
if (isMain(import.meta.url)) {
    const fromArgs = process.argv.slice(2);
    if (fromArgs[0] === "--queue") {
        // The merge queue: newline-separated paths on stdin (git diff --name-only). Prints `rust=`, `frontend=`, `cef=` and `proofs=`.
        const queue = classifyQueueEntry((await readStdin()).split("\n").filter((l) => l.trim() !== ""));
        console.log(`rust=${queue.rust}`);
        console.log(`frontend=${queue.frontend}`);
        console.log(`cef=${queue.cef}`);
        console.log(`proofs=${queue.proofs}`);
        console.error(`ci-classify-changes: ${queue.reason}`);
        process.exit(0);
    }
    const input = fromArgs.length > 0 ? null : await readStdin();
    let result;
    if (input !== null && input.trimStart().startsWith("[")) {
        // The PR files API's entries, with patches (R7). Unparseable JSON is
        // malformed input: run everything (R2).
        let entries = null;
        try {
            entries = JSON.parse(input);
        } catch {
            entries = null;
        }
        result = classifyPullFiles(entries);
    } else {
        result = { ...classifyChanges(fromArgs.length > 0 ? fromArgs : input.split("\n")), version_only: false };
    }
    console.log(`rust=${result.rust}`);
    console.log(`frontend=${result.frontend}`);
    console.log(`frontend_build=${result.frontend_build}`);
    console.log(`docs_only=${result.docs_only}`);
    console.log(`docs_index=${result.docs_index}`);
    console.log(`cef=${result.cef}`);
    console.log(`look=${result.look}`);
    console.log(`srv=${result.srv}`);
    console.log(`deps=${result.deps}`);
    console.log(`proofs=${result.proofs}`);
    console.log(`version_only=${result.version_only}`);
    console.error(`ci-classify-changes: ${result.reason}`);
}
